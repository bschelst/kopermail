// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Templates like The Bat! has them: each one is for new mail, replies or forwards,
//! and every account can start with a default one per kind.

use lang::tr;
use serde::{Deserialize, Serialize};

use crate::model::{
    MAX_SNIPPETS, Mail, Signature, clean_accounts, fits, snippet_for, snippet_name,
};

/// What a template is for. Reply all uses the reply ones.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TemplateKind {
    #[default]
    New,
    Reply,
    Forward,
}

impl TemplateKind {
    pub const ALL: [TemplateKind; 3] = [Self::New, Self::Reply, Self::Forward];

    pub fn label(self) -> &'static str {
        match self {
            Self::New => tr!("New mail"),
            Self::Reply => tr!("Reply"),
            Self::Forward => tr!("Forward"),
        }
    }
}

/// "My templates": a reusable subject and body. Local too, outlook has no api for them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Template {
    pub name: String,
    #[serde(default)]
    pub subject: String,
    pub body: String,
    /// the accounts it is for (their ids), empty: all of them
    #[serde(default)]
    pub accounts: Vec<String>,
    /// old files have no kind, those were all used for new mail
    #[serde(default)]
    pub kind: TemplateKind,
    /// the signature that comes with it, None: the one of the account
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub signature: Option<String>,
}

/// The default templates of one account, or of all accounts when `account` is empty.
/// None: nothing of its own (an account follows the all accounts one then).
/// Some(""): on purpose no template for this account.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct TemplateDefault {
    #[serde(default)]
    pub account: String,
    #[serde(default)]
    pub new: Option<String>,
    #[serde(default)]
    pub reply: Option<String>,
    #[serde(default)]
    pub forward: Option<String>,
}

impl TemplateDefault {
    pub fn get(&self, kind: TemplateKind) -> Option<&String> {
        match kind {
            TemplateKind::New => self.new.as_ref(),
            TemplateKind::Reply => self.reply.as_ref(),
            TemplateKind::Forward => self.forward.as_ref(),
        }
    }

    pub fn set(&mut self, kind: TemplateKind, name: Option<String>) {
        match kind {
            TemplateKind::New => self.new = name,
            TemplateKind::Reply => self.reply = name,
            TemplateKind::Forward => self.forward = name,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.new.is_none() && self.reply.is_none() && self.forward.is_none()
    }
}

/// most lines of defaults kept (all accounts plus one per account)
const MAX_TEMPLATE_DEFAULTS: usize = 33;

pub(crate) fn clean_templates(list: Vec<Template>, signatures: &[Signature]) -> Vec<Template> {
    let mut out: Vec<Template> = list
        .into_iter()
        .map(|t| Template {
            name: snippet_name(&t.name),
            accounts: clean_accounts(t.accounts),
            // a signature that is gone (or never was) is no signature
            signature: t
                .signature
                .filter(|n| signatures.iter().any(|s| &s.name == n)),
            ..t
        })
        .filter(|t| !t.name.is_empty() && fits(&t.body) && fits(&t.subject))
        .collect();
    out.truncate(MAX_SNIPPETS);
    out
}

pub(crate) fn clean_template_defaults(
    list: Vec<TemplateDefault>,
    templates: &[Template],
) -> Vec<TemplateDefault> {
    let mut out: Vec<TemplateDefault> = Vec::new();
    for d in list {
        let all = d.account.is_empty();
        let id_ok = all || clean_accounts(vec![d.account.clone()]).len() == 1;
        if !id_ok || out.iter().any(|x| x.account == d.account) {
            continue;
        }
        let mut clean = TemplateDefault {
            account: d.account.clone(),
            ..Default::default()
        };
        for kind in TemplateKind::ALL {
            let v = d.get(kind).cloned().filter(|n| {
                // "" (no template) only means something for one account
                (n.is_empty() && !all)
                    || templates.iter().any(|t| &t.name == n && t.kind == kind)
            });
            clean.set(kind, v);
        }
        if !clean.is_empty() && out.len() < MAX_TEMPLATE_DEFAULTS {
            out.push(clean);
        }
    }
    out
}

impl Mail {
    /// The templates one account may use.
    pub fn templates_for(&self, account: &str) -> Vec<Template> {
        self.templates
            .iter()
            .filter(|t| snippet_for(&t.accounts, account))
            .cloned()
            .collect()
    }

    /// The template a mail of this kind starts with: the one of the account, else the
    /// one for all accounts. None: start like before, empty.
    pub fn default_template(&self, account: &str, kind: TemplateKind) -> Option<&Template> {
        let of = |acct: &str| {
            self.template_defaults
                .iter()
                .find(|d| d.account == acct)
                .and_then(|d| d.get(kind))
        };
        let name = match of(account) {
            Some(n) if n.is_empty() => return None,
            Some(n) => n,
            None => of("")?,
        };
        self.templates
            .iter()
            .find(|t| &t.name == name && t.kind == kind && snippet_for(&t.accounts, account))
    }

    /// Set (or clear with None) the default template of one account ("" = all accounts).
    /// A line with nothing set any more goes away.
    pub fn set_template_default(&mut self, account: &str, kind: TemplateKind, name: Option<String>) {
        let list = &mut self.template_defaults;
        match list.iter().position(|d| d.account == account) {
            Some(i) => {
                list[i].set(kind, name);
                if list[i].is_empty() {
                    list.remove(i);
                }
            }
            None if name.is_some() => {
                let mut d = TemplateDefault {
                    account: account.to_owned(),
                    ..Default::default()
                };
                d.set(kind, name);
                list.push(d);
            }
            None => {}
        }
    }

    /// Is this template the default of this kind somewhere (all accounts or one)?
    pub fn template_is_default(&self, name: &str, kind: TemplateKind) -> bool {
        self.template_defaults
            .iter()
            .any(|d| d.get(kind).is_some_and(|n| n == name))
    }

    /// Has this kind a real default anywhere? ("" = on purpose none, counts not)
    pub fn kind_has_default(&self, kind: TemplateKind) -> bool {
        self.template_defaults
            .iter()
            .any(|d| d.get(kind).is_some_and(|n| !n.is_empty()))
    }

    /// Takes this name away as default of this kind, in every line.
    fn clear_template_default(&mut self, name: &str, kind: TemplateKind, keep: &dyn Fn(&str) -> bool) {
        let spots: Vec<String> = self
            .template_defaults
            .iter()
            .filter(|d| d.get(kind).is_some_and(|n| n == name) && !keep(&d.account))
            .map(|d| d.account.clone())
            .collect();
        for acct in spots {
            self.set_template_default(&acct, kind, None);
        }
    }

    /// After a save in the template editor: the "start every ... with it" box into the
    /// defaults. `old` is the template like it was before (None for a new one), `was_on`
    /// the box when the editor opened. Call it after the template list has the new one.
    pub fn sync_template_default(&mut self, old: Option<&Template>, new: &Template, was_on: bool, on: bool) {
        // a rename: every default with the old name gets the new one
        if let Some(o) = old.filter(|o| o.name != new.name) {
            for d in self.template_defaults.iter_mut() {
                for k in TemplateKind::ALL {
                    if d.get(k).is_some_and(|n| *n == o.name) {
                        d.set(k, Some(new.name.clone()));
                    }
                }
            }
        }
        // another kind: it is no default of the old kind anymore
        if let Some(o) = old.filter(|o| o.kind != new.kind) {
            self.clear_template_default(&new.name, o.kind, &|_| false);
        }
        if !on {
            self.clear_template_default(&new.name, new.kind, &|_| false);
            return;
        }
        // box stays on and nothing else changed: the choices of the table stay like they are
        let same = old.is_some_and(|o| o.kind == new.kind && o.accounts == new.accounts);
        if was_on && same {
            return;
        }
        if new.accounts.is_empty() {
            self.set_template_default("", new.kind, Some(new.name.clone()));
        } else {
            // only for its own accounts, not anymore for all or for others
            let mine = new.accounts.clone();
            self.clear_template_default(&new.name, new.kind, &|a| mine.iter().any(|m| m == a));
            for a in &new.accounts {
                self.set_template_default(a, new.kind, Some(new.name.clone()));
            }
        }
    }

    /// The signature a template brings along, when it has one for this account.
    pub fn template_signature(&self, t: &Template, account: &str) -> Option<&Signature> {
        self.signature(t.signature.as_deref())
            .filter(|s| snippet_for(&s.accounts, account))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tpl(name: &str, kind: TemplateKind) -> Template {
        Template {
            name: name.into(),
            subject: String::new(),
            body: "<div>x</div>".into(),
            accounts: Vec::new(),
            kind,
            signature: None,
        }
    }

    #[test]
    fn old_files_without_kind_are_new_mail() {
        let t: Template = serde_json::from_str(r#"{"name":"a","body":"b"}"#).unwrap();
        assert_eq!(t.kind, TemplateKind::New);
        assert_eq!(t.signature, None);
        let t: Template =
            serde_json::from_str(r#"{"name":"a","body":"b","kind":"forward"}"#).unwrap();
        assert_eq!(t.kind, TemplateKind::Forward);
        // and back the same
        let json = serde_json::to_string(&t).unwrap();
        assert!(json.contains("\"kind\":\"forward\""));
        assert!(!json.contains("signature"));
        // the whole mail part of an old file still reads
        let m: Mail = serde_json::from_str(r#"{"templates":[{"name":"a","body":"b"}]}"#).unwrap();
        assert!(m.template_defaults.is_empty());
        assert_eq!(m.templates[0].kind, TemplateKind::New);
    }

    #[test]
    fn sanitizing_drops_unknown_names_and_bad_ids() {
        let sigs = vec![Signature {
            name: "Work".into(),
            text: "w".into(),
            accounts: Vec::new(),
        }];
        let mut a = tpl("  A\u{7}  ", TemplateKind::Reply);
        a.signature = Some("Gone".into());
        let mut b = tpl("B", TemplateKind::New);
        b.signature = Some("Work".into());
        let list = clean_templates(vec![a, b, tpl("", TemplateKind::New)], &sigs);
        assert_eq!(list.len(), 2);
        assert_eq!(list[0].name, "A");
        assert_eq!(list[0].signature, None);
        assert_eq!(list[1].signature.as_deref(), Some("Work"));
        let defaults = clean_template_defaults(
            vec![
                TemplateDefault {
                    account: "".into(),
                    // B is no reply template, A is
                    reply: Some("B".into()),
                    new: Some("B".into()),
                    forward: Some("".into()),
                },
                TemplateDefault {
                    account: "bad id!".into(),
                    new: Some("B".into()),
                    ..Default::default()
                },
                TemplateDefault {
                    account: "acc1".into(),
                    reply: Some("A".into()),
                    new: Some("".into()),
                    ..Default::default()
                },
                // twice the same account: the first one counts
                TemplateDefault {
                    account: "acc1".into(),
                    forward: Some("A".into()),
                    ..Default::default()
                },
                TemplateDefault {
                    account: "acc2".into(),
                    new: Some("Nope".into()),
                    ..Default::default()
                },
            ],
            &list,
        );
        assert_eq!(defaults.len(), 2);
        assert_eq!(defaults[0].account, "");
        assert_eq!(defaults[0].new.as_deref(), Some("B"));
        assert_eq!(defaults[0].reply, None);
        assert_eq!(defaults[0].forward, None);
        assert_eq!(defaults[1].account, "acc1");
        assert_eq!(defaults[1].reply.as_deref(), Some("A"));
        assert_eq!(defaults[1].new.as_deref(), Some(""));
        assert_eq!(defaults[1].forward, None);
    }

    #[test]
    fn the_account_goes_over_all_accounts() {
        let mut only_b = tpl("OnlyB", TemplateKind::Reply);
        only_b.accounts = vec!["b".into()];
        let m = Mail {
            templates: vec![
                tpl("General", TemplateKind::Reply),
                tpl("Own", TemplateKind::Reply),
                tpl("NewOne", TemplateKind::New),
                only_b,
            ],
            template_defaults: vec![
                TemplateDefault {
                    account: "".into(),
                    reply: Some("General".into()),
                    new: Some("NewOne".into()),
                    ..Default::default()
                },
                TemplateDefault {
                    account: "a".into(),
                    reply: Some("Own".into()),
                    new: Some("".into()),
                    ..Default::default()
                },
                TemplateDefault {
                    account: "c".into(),
                    reply: Some("OnlyB".into()),
                    ..Default::default()
                },
            ],
            ..Mail::default()
        };
        let name = |acct: &str, k| m.default_template(acct, k).map(|t| t.name.as_str());
        assert_eq!(name("a", TemplateKind::Reply), Some("Own"));
        assert_eq!(name("b", TemplateKind::Reply), Some("General"));
        // "" for the account: none, also when all accounts has one
        assert_eq!(name("a", TemplateKind::New), None);
        assert_eq!(name("b", TemplateKind::New), Some("NewOne"));
        assert_eq!(name("b", TemplateKind::Forward), None);
        // a template that is not for that account is not used
        assert_eq!(name("c", TemplateKind::Reply), None);
        // no defaults at all: none
        assert_eq!(Mail::default().default_template("a", TemplateKind::New), None);
    }

    fn reply_of(m: &Mail, acct: &str) -> Option<String> {
        m.template_defaults
            .iter()
            .find(|d| d.account == acct)
            .and_then(|d| d.reply.clone())
    }

    #[test]
    fn the_box_makes_it_default_for_all_accounts() {
        let t = tpl("Thanks", TemplateKind::Reply);
        let mut m = Mail {
            templates: vec![t.clone()],
            ..Mail::default()
        };
        assert!(!m.kind_has_default(TemplateKind::Reply));
        m.sync_template_default(None, &t, false, true);
        assert_eq!(reply_of(&m, "").as_deref(), Some("Thanks"));
        assert!(m.template_is_default("Thanks", TemplateKind::Reply));
        assert!(m.kind_has_default(TemplateKind::Reply));
        assert!(!m.kind_has_default(TemplateKind::New));
        assert_eq!(m.default_template("x", TemplateKind::Reply).map(|t| t.name.as_str()), Some("Thanks"));
        // off again: gone, and the empty line too
        m.sync_template_default(Some(&t), &t, true, false);
        assert!(!m.template_is_default("Thanks", TemplateKind::Reply));
        assert!(m.template_defaults.is_empty());
    }

    #[test]
    fn the_box_with_accounts_sets_each_account() {
        let mut t = tpl("Thanks", TemplateKind::Reply);
        let old = t.clone();
        let mut m = Mail::default();
        // it was the all accounts default
        m.set_template_default("", TemplateKind::Reply, Some("Thanks".into()));
        m.set_template_default("c", TemplateKind::Reply, Some("Thanks".into()));
        t.accounts = vec!["a".into(), "b".into()];
        m.sync_template_default(Some(&old), &t, true, true);
        assert_eq!(reply_of(&m, "a").as_deref(), Some("Thanks"));
        assert_eq!(reply_of(&m, "b").as_deref(), Some("Thanks"));
        // not for all accounts and not for c anymore
        assert_eq!(reply_of(&m, ""), None);
        assert_eq!(reply_of(&m, "c"), None);
    }

    #[test]
    fn another_kind_moves_the_default_along() {
        let old = tpl("Hi", TemplateKind::Reply);
        let mut m = Mail::default();
        m.set_template_default("", TemplateKind::Reply, Some("Hi".into()));
        m.set_template_default("a", TemplateKind::Reply, Some("Hi".into()));
        let mut new = old.clone();
        new.kind = TemplateKind::Forward;
        m.sync_template_default(Some(&old), &new, true, true);
        assert!(!m.template_is_default("Hi", TemplateKind::Reply));
        assert!(m.template_is_default("Hi", TemplateKind::Forward));
        // the box off with another kind: no default anywhere
        let mut m2 = Mail::default();
        m2.set_template_default("", TemplateKind::Reply, Some("Hi".into()));
        m2.sync_template_default(Some(&old), &new, true, false);
        assert!(m2.template_defaults.is_empty());
    }

    #[test]
    fn unchanged_box_keeps_the_table_choices_and_follows_a_rename() {
        let old = tpl("Hi", TemplateKind::Reply);
        let mut m = Mail::default();
        // only for account a, picked in the table
        m.set_template_default("a", TemplateKind::Reply, Some("Hi".into()));
        m.set_template_default("", TemplateKind::New, Some("Other".into()));
        let mut new = old.clone();
        new.name = "Hello".into();
        m.sync_template_default(Some(&old), &new, true, true);
        assert_eq!(reply_of(&m, "a").as_deref(), Some("Hello"));
        assert_eq!(reply_of(&m, ""), None);
        // another template stays alone
        assert!(m.template_is_default("Other", TemplateKind::New));
        // "" (on purpose none) is no default
        let mut m3 = Mail::default();
        m3.set_template_default("a", TemplateKind::Reply, Some(String::new()));
        assert!(!m3.kind_has_default(TemplateKind::Reply));
        // clearing what is not there makes no line
        m3.set_template_default("b", TemplateKind::New, None);
        assert_eq!(m3.template_defaults.len(), 1);
    }
}
