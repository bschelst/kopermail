// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! More --demo-open values, for the offline folders, folder labels, template
//! variables and the languages of Translate. Made-up data, never a real cache.

use std::sync::Arc;
use std::sync::atomic::Ordering::Relaxed;

use gpui::{App, Context, Entity};
use mail::offline::OfflineProgress;

use crate::settings::{Section, SnippetKind};
use crate::state::Shell;

/// the template of the demos, with variables
pub(crate) const DEMO_TEMPLATE: &str = "<div>{{KM_If:\"{{KM_OFromFName}}\":\"Hello {{KM_OFromFName}},\":\"Hello,\"}}</div>\
    <div><br></div><div>{{KM_Greeting}}! Thanks for your mail of {{KM_ODate}} about \
    \"{{KM_Subj}}\".</div><div>{{KM_Cursor}}</div><div><br></div>\
    <div>Kind regards,</div><div>{{KM_MyName}}</div><div>Week {{KM_Week}}, {{KM_DateFormat=\"dd-MM-yyyy\"}}</div>";

pub(crate) fn demo_template() -> settings::Template {
    settings::Template {
        name: "Thanks".into(),
        subject: "RE: {{KM_Subj}}".into(),
        body: DEMO_TEMPLATE.into(),
        accounts: Vec::new(),
        kind: settings::TemplateKind::Reply,
        signature: None,
    }
}

/// Three signatures, one per account, and an other address on the imap account.
fn from_setup(s: &mut Shell) {
    use settings::{Signature, SignatureDefault};
    crate::demo_accounts::setup(s, "accounts");
    let sig = |name: &str, text: &str| Signature {
        name: name.into(),
        text: text.into(),
        accounts: Vec::new(),
    };
    let m = &mut s.settings.mail;
    m.signatures = vec![
        sig("Work", "<div>Alex Morgan</div><div>Project lead, Example Ltd</div>"),
        sig("Home", "<div>Greetings,</div><div><b>Alex</b></div>"),
        sig("Short", "<div>Alex (short)</div>"),
    ];
    m.signature_new = Some("Work".into());
    m.signature_reply = Some("Work".into());
    let imap = crate::demo_accounts::IMAP_ID;
    m.signature_defaults = vec![SignatureDefault {
        account: imap.into(),
        new: Some("Home".into()),
        reply: Some("Short".into()),
    }];
    m.send_from.insert(imap.into(), vec!["Info <info@example.org>".into()]);
    m.auto_copies.insert(
        imap.into(),
        settings::AutoCopies { bcc: vec!["archive@example.org".into()], ..Default::default() },
    );
}

/// Templates of each kind with defaults for all accounts and two signatures, for
/// --demo-open=template-defaults, template-edit and template-reply.
fn template_defaults_setup(s: &mut Shell) {
    use settings::{Signature, Template, TemplateDefault, TemplateKind};
    let sig = |name: &str, text: &str| Signature {
        name: name.into(),
        text: text.into(),
        accounts: Vec::new(),
    };
    let tpl = |name: &str, kind, subject: &str, body: &str, signature: Option<&str>| Template {
        name: name.into(),
        subject: subject.into(),
        body: body.into(),
        accounts: Vec::new(),
        kind,
        signature: signature.map(String::from),
    };
    let m = &mut s.settings.mail;
    m.signatures = vec![
        sig("Work", "<div>Alex Morgan</div><div>Project lead, Example Ltd</div>"),
        sig("Short", "<div>Alex</div>"),
    ];
    m.signature_new = Some("Work".into());
    m.signature_reply = Some("Work".into());
    let mut thanks = demo_template();
    thanks.signature = Some("Short".into());
    // a signature by name in the text: that one, and no second one under it
    thanks.body.push_str("<div><br></div><div>{{KM_Signature:\"Work\"}}</div>");
    m.templates = vec![
        tpl(
            "Hello",
            TemplateKind::New,
            "",
            "<div>Hello,</div><div><br></div><div>{{KM_Cursor}}</div>",
            None,
        ),
        thanks,
        tpl(
            "Quick answer",
            TemplateKind::Reply,
            "",
            "<div>Hi {{KM_OFromFName}}, noted. {{KM_Cursor}}</div>",
            None,
        ),
        tpl(
            "Pass on",
            TemplateKind::Forward,
            "",
            "<div>FYI, see below.{{KM_Cursor}}</div>",
            Some("Short"),
        ),
    ];
    m.template_defaults = vec![TemplateDefault {
        account: String::new(),
        new: Some("Hello".into()),
        reply: Some("Thanks".into()),
        forward: Some("Pass on".into()),
    }];
    // a name for {{KM_MyName}}, the demo has no real account
    if s.account.is_none() {
        s.account = Some(("Alex Morgan".into(), "you@example.com".into()));
    }
    // a few more accounts so the defaults table has lines, one with a long name
    let extra = [
        ("demo2", "sales@example.com"),
        ("demo3", "support@example.org"),
        ("demo4", "a.very.long.mailbox.name.for.testing@subsidiary.example.com"),
        ("demo5", "private@example.net"),
        ("demo6", "board@example.com"),
        ("demo7", "invoices@example.com"),
    ];
    for (id, addr) in extra {
        if !s.settings.accounts.iter().any(|a| a.id == id) {
            s.settings.accounts.push(settings::ExtraAccount {
                id: id.into(),
                address: addr.into(),
                name: String::new(),
                kind: settings::AccountKind::Personal,
            });
        }
    }
    defaults_for_some(s);
}

/// Own choices for two of the extra accounts, the rest follows all accounts.
fn defaults_for_some(s: &mut Shell) {
    let d = |account: &str, reply: Option<&str>, forward: Option<&str>| settings::TemplateDefault {
        account: account.into(),
        new: None,
        reply: reply.map(String::from),
        forward: forward.map(String::from),
    };
    let m = &mut s.settings.mail;
    m.template_defaults.push(d("demo2", Some("Quick answer"), None));
    m.template_defaults.push(d("demo4", None, Some("")));
}

/// Offline marks, a fill on its way and a label, as the pane shows them.
fn offline_setup(s: &mut Shell) {
    let acct = s.active_id.clone();
    s.settings.storage.set_offline(&acct, "p-alpha", true);
    s.settings.storage.set_offline(&acct, "archive", true);
    s.settings
        .general
        .set_folder_label(&acct, "news", Some("Reading list"));
    let filling = Arc::new(OfflineProgress::default());
    filling.ready.store(1240, Relaxed);
    filling.total.store(3800, Relaxed);
    filling.bytes.store(412 * 1024 * 1024, Relaxed);
    filling.running.store(true, Relaxed);
    let done = Arc::new(OfflineProgress::default());
    done.ready.store(152, Relaxed);
    done.total.store(152, Relaxed);
    done.bytes.store(23 * 1024 * 1024, Relaxed);
    s.offline_jobs
        .insert(crate::folder_labels::key(&acct, "p-alpha"), filling);
    s.offline_jobs
        .insert(crate::folder_labels::key(&acct, "archive"), done);
    s.relabel_all();
}

/// The values without a window. True when the value was one of these.
pub(crate) fn run(s: &mut Shell, open: &str, cx: &mut Context<Shell>) -> bool {
    match open {
        // a new mail with the files of KOPERMAIL_DEMO_FILES (comma list) dropped on it
        // the contacts behind the To button, open
        "compose-book" => {
            s.open_compose(mail::ComposeKind::New, cx);
            cx.spawn(async move |this, cx| {
                for _ in 0..50 {
                    cx.background_executor().timer(std::time::Duration::from_millis(100)).await;
                    let tab = this.update(cx, |s, _| s.compose_tabs.last().cloned()).ok().flatten();
                    let win = cx.update(|cx| cx.windows().first().copied());
                    if let (Some(c), Some(w)) = (tab, win) {
                        let _ = w.update(cx, |_, window, cx| {
                            c.update(cx, |v, cx| v.demo_book(window, cx))
                        });
                        return;
                    }
                }
            })
            .detach();
        }
        "compose-attach" => {
            s.open_compose(mail::ComposeKind::New, cx);
            let paths: Vec<std::path::PathBuf> = std::env::var("KOPERMAIL_DEMO_FILES")
                .unwrap_or_default()
                .split(',')
                .filter(|p| !p.trim().is_empty())
                .map(std::path::PathBuf::from)
                .collect();
            // the tab is made at the next frame
            cx.spawn(async move |this, cx| {
                for _ in 0..50 {
                    cx.background_executor().timer(std::time::Duration::from_millis(100)).await;
                    let tab = this.update(cx, |s, _| s.compose_tabs.last().cloned()).ok().flatten();
                    if let Some(c) = tab {
                        c.update(cx, |v, cx| v.demo_attach(paths, cx));
                        return;
                    }
                }
            })
            .detach();
        }
        "offline" | "storage-offline" => offline_setup(s),
        // the question before a whole account goes offline, with the disk estimate
        "offline-account-ask" => s.toggle_account_offline(s.active_id.clone(), cx),
        "storage-offline-account" => {
            offline_setup(s);
            let acct = s.active_id.clone();
            s.settings.storage.set_account_offline(&acct, true);
        }
        "offline-big" => {
            if let Some(f) = s.folders.iter_mut().find(|f| f.id == "news") {
                f.total = 12_480;
            }
            s.toggle_offline(s.active_id.clone(), "news".into(), cx);
        }
        "template-vars" | "template-auto" | "compose-template" => {
            s.settings.mail.templates = vec![demo_template()];
            // a name for {{KM_MyName}}, the demo has no real account
            if s.account.is_none() {
                s.account = Some(("Alex Morgan".into(), "you@example.com".into()));
            }
            if let Some(first) = s.visible_messages().first().map(|m| m.id.clone()) {
                s.open_message(first.clone(), cx);
                if open == "compose-template" {
                    s.open_compose(mail::ComposeKind::Reply(first), cx);
                }
            }
        }
        "template-defaults" | "template-edit" | "template-preview" => template_defaults_setup(s),
        // the AI box of the template editor, with a made up assistant that never starts
        "template-ai" | "template-ai-done" | "template-new" => {
            template_defaults_setup(s);
            if open != "template-new" {
                s.settings.agents.profiles = vec![agents::AgentProfile {
                    id: "demo".into(),
                    name: "Helper".into(),
                    command: "helper".into(),
                    ..Default::default()
                }];
                s.settings.agents.chosen = Some("demo".into());
            }
        }
        "pending" => pending_setup(s, cx),
        // the search box with a made up assistant: scope, sparkle, Ask AI
        "search-ai" => {
            s.settings.agents.profiles = vec![agents::AgentProfile {
                id: "demo".into(),
                name: "Helper".into(),
                command: "helper".into(),
                ..Default::default()
            }];
            s.settings.agents.chosen = Some("demo".into());
            s.settings.agents.panel = "right".into();
        }
        // the org explorer with made-up people (org-light in the light theme)
        "org" | "org-light" => org_setup(s, open == "org-light", cx),
        // the bar that names the account a sign-in window is for
        "sign-in-needed" => {
            s.session = outlook_core::SessionState::NeedsSignIn;
            s.account = Some(("Dana Peeters".into(), "dana.peeters@contoso.example".into()));
        }
        // the open account and five more wait: the Sign in buttons and "and N more"
        "signin" | "signin-light" => {
            if open == "signin-light" {
                s.update_settings(|st| st.appearance.shade = ::settings::Shade::Light, cx);
            }
            s.session = outlook_core::SessionState::NeedsSignIn;
            s.account = Some(("Dana Peeters".into(), "dana.peeters@example.com".into()));
            crate::demo_accounts::waiting_sign_ins(s);
        }
        o if crate::demo_accounts::MODES.contains(&o) => crate::demo_accounts::setup(s, open),
        o if crate::demo_groups::MODES.contains(&o) => crate::demo_groups::setup(s, o, cx),
        // more accounts with a signature each, to switch the From of a new mail and a reply
        "compose-from" | "compose-from-reply" => {
            from_setup(s);
            let first = s.visible_messages().first().map(|m| m.id.clone());
            match first.filter(|_| open == "compose-from-reply") {
                Some(id) => {
                    s.open_message(id.clone(), cx);
                    s.open_compose(mail::ComposeKind::Reply(id), cx);
                }
                None => s.open_compose(mail::ComposeKind::New, cx),
            }
        }
        "template-reply" => {
            template_defaults_setup(s);
            if let Some(first) = s.visible_messages().first().map(|m| m.id.clone()) {
                s.open_message(first.clone(), cx);
                s.open_compose(mail::ComposeKind::Reply(first), cx);
            }
        }
        "agents" | "agents-langs" => {
            s.settings.agents.translate_into = vec!["en".into(), "nl".into(), "fr".into()];
            return open == "agents-langs";
        }
        // the model choice: a agent on automatic, one with a picked model, a api on
        // the newest of a family
        "agents-models" | "agents-form-cli" | "agents-form-api" => {
            let mut picked = agents::AgentProfile::claude_host();
            picked.model = "opus".into();
            let mut open_ai = agents::AgentProfile::openai();
            if let agents::AgentBackend::OpenAi { model, .. } = &mut open_ai.backend {
                *model = format!("{}gpt-mini", agents::newest::NEWEST);
            }
            s.settings.agents.profiles = vec![
                picked,
                agents::AgentProfile::codex_host(),
                agents::AgentProfile::anthropic(),
                open_ai,
            ];
            s.settings.agents.chosen = Some("claude-host".into());
        }
        "translate-pick" | "translate-menu" => {
            if let Some(first) = s.visible_messages().first().map(|m| m.id.clone()) {
                s.open_message(first, cx);
            }
            s.settings.agents.profiles = vec![agents::AgentProfile {
                id: "demo".into(),
                name: "Helper".into(),
                command: "helper".into(),
                ..Default::default()
            }];
            s.settings.agents.chosen = Some("demo".into());
            s.settings.agents.panel = "right".into();
            s.settings.agents.translate_into =
                ["en", "nl", "fr", "de", "es"].map(String::from).to_vec();
            s.ai.open = true;
        }
        "dict-picker" | "compose-spell" => spell_setup(s, open == "compose-spell", cx),
        o if crate::demo_smime::MODES.contains(&o) => crate::demo_smime::setup(s, o, cx),
        _ => return false,
    }
    cx.notify();
    true
}

/// Spelling in english and dutch (the system ones), the mail to Ann starts in dutch.
fn spell_setup(s: &mut Shell, compose: bool, cx: &mut Context<Shell>) {
    s.settings.mail.spell_languages = vec!["en_US".into(), "nl_NL".into()];
    s.settings
        .mail
        .spell_by_recipient
        .insert("ann@example.com".into(), "nl_NL".into());
    crate::spell::reload(crate::spell::wanted(&s.settings.mail.spell_languages), Vec::new());
    if compose {
        let draft = mail::Draft {
            to: vec!["Ann <ann@example.com>".into()],
            subject: "Planning".into(),
            body: "<div>Hallo Ann,</div><div>Hier is de planing voor volgende week, \
                   with some english words in it.</div>"
                .into(),
            html: true,
            ..mail::Draft::default()
        };
        s.open_compose_with(mail::ComposeKind::New, Some((draft, None)), cx);
    }
}

/// The values that need the window, after `run`.
pub(crate) fn with_window(shell: &Entity<Shell>, open: &str, cx: &mut App) {
    let handle = shell.read(cx).main_window;
    let shell = shell.clone();
    let open = open.to_owned();
    let _ = handle.update(cx, |_, window, cx| {
        shell.update(cx, |s, cx| match open.as_str() {
            "storage-offline" | "storage-offline-account" => {
                s.open_section(Section::StorageOffline, window, cx)
            }
            o if o.starts_with("shortcuts") => crate::keymap::demo(s, o, window, cx),
            "template-vars" | "template-auto" => {
                s.open_section(Section::Signatures, window, cx);
                s.edit_snippet(SnippetKind::Template, Some("Thanks".into()), window, cx);
                if open == "template-vars" {
                    s.open_snippet_vars(window, cx);
                } else if let Some(e) = s.snippet_edit.as_ref().map(|e| e.editor.clone()) {
                    // the typing itself comes from outside (xdotool), so the list
                    // follows real key presses
                    e.update(cx, |e, cx| e.focus_end(window, cx));
                }
            }
            "template-defaults" => s.open_section(Section::Signatures, window, cx),
            "template-edit" | "template-preview" => {
                s.open_section(Section::Signatures, window, cx);
                s.edit_snippet(SnippetKind::Template, Some("Thanks".into()), window, cx);
                if open == "template-preview" {
                    s.open_template_preview(cx);
                }
            }
            "template-ai" | "template-ai-done" => {
                s.open_section(Section::Signatures, window, cx);
                s.edit_snippet(SnippetKind::Template, Some("Thanks".into()), window, cx);
                s.toggle_snippet_ai(window, cx);
                if open == "template-ai-done" {
                    s.snippet_ai_run(crate::tvars::assist::Ask::Improve, cx);
                }
            }
            "template-new" => {
                s.open_section(Section::Signatures, window, cx);
                s.edit_snippet(SnippetKind::Template, None, window, cx);
            }
            "translate-pick" => s.open_lang_pick(window, cx),
            o if crate::demo_accounts::MODES.contains(&o) => {
                crate::demo_accounts::with_window(s, &open, window, cx)
            }
            o if crate::demo_groups::MODES.contains(&o) => {
                crate::demo_groups::with_window(s, o, window, cx)
            }
            _ => {}
        });
    });
}

/// --demo-open=pending: a few changes made "without a connection" that wait, the
/// status bar shows them. Only in the cache of the demo, which is in memory.
fn pending_setup(s: &mut Shell, cx: &mut Context<Shell>) {
    use store::{PendingOp, Place};
    let ids: Vec<String> = s.visible_messages().iter().take(3).map(|m| m.id.clone()).collect();
    let account = s.active_id.clone();
    let ops = [
        PendingOp::Read(true),
        PendingOp::Flag(true),
        PendingOp::Move(Place::Archive),
    ];
    if let Ok(mut st) = s.store.lock() {
        for (id, op) in ids.iter().zip(ops.iter()) {
            if let Ok(store::Added::Row(_)) = st.pending_add(&account, id, op)
                && matches!(op, PendingOp::Move(_))
                && let Ok(rows) = st.pending(&account)
                && let Some(row) = rows.last()
            {
                let _ = st.pending_failed(row, "no answer within 30 s", false);
            }
        }
        let _ = st.pending_reapply();
    }
    s.refresh_lists(cx);
    s.refresh_pending();
}

/// A made-up org chart: two managers, the person, peers and reports.
fn org_setup(s: &mut Shell, light: bool, cx: &mut Context<Shell>) {
    let who = |name: &str, title: &str, addr: &str| mail::org::Person {
        id: addr.into(),
        name: name.into(),
        title: title.into(),
        department: "Engineering".into(),
        address: addr.into(),
        ..Default::default()
    };
    s.org.view = Some(mail::org::OrgView {
        managers: vec![
            who("Robin Claes", "Head of Engineering", "robin@contoso.example"),
            who("Sam Wouters", "Engineering Manager", "sam@contoso.example"),
        ],
        person: who("Dana Peeters", "Senior Engineer", "dana@contoso.example"),
        peers: vec![
            who("Alex Mertens", "Engineer", "alex@contoso.example"),
            who("Jo Maes", "Designer", "jo@contoso.example"),
        ],
        reports: vec![
            who("Lien Janssens", "Engineer", "lien@contoso.example"),
            who("Tom Peeters", "Intern", "tom@contoso.example"),
        ],
    });
    if light {
        s.update_settings(|st| st.appearance.shade = ::settings::Shade::Light, cx);
    }
    s.view = crate::state::View::Org;
}

/// demo: the form of a assistant open, a api one with a model list as if loaded
pub(crate) fn agents_form(s: &mut Shell, api: bool, window: &mut gpui::Window, cx: &mut gpui::Context<Shell>) {
    let Some(p) = s.settings.agents.profiles.get(if api { 2 } else { 0 }).cloned() else {
        return;
    };
    let id = p.id.clone();
    s.open_profile_form(p, Some(id), window, cx);
    if api && let Some(f) = s.ai.form.as_mut() {
        f.models = ["claude-haiku-5-5", "claude-opus-5-5", "claude-sonnet-5", "claude-sonnet-5-5"]
            .map(String::from)
            .to_vec();
        f.families = ["haiku", "opus", "sonnet"].map(String::from).to_vec();
    }
}
