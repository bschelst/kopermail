// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The demo screens of --demo-open, to look at a page without a account.

use super::*;

/// --demo-open=reader|compose|settings, to look at one screen without clicking.
pub(super) fn demo_open(shell: &gpui::Entity<Shell>, cx: &mut App) {
    let open = std::env::args().find_map(|a| a.strip_prefix("--demo-open=").map(str::to_owned));
    let Some(open) = open else { return };
    shell.update(cx, |s, cx| match open.as_str() {
        "reader" | "compose" | "compose-draw" => {
            if let Some(first) = s.visible_messages().first().map(|m| m.id.clone()) {
                s.open_message(first, cx);
            }
            if open.starts_with("compose") {
                s.open_compose(mail::ComposeKind::New, cx);
            }
        }
        // the mail with an old mail under it; "forward-file" forwards it as a file
        "quote" | "forward-file" => {
            s.open_message("demo-3".into(), cx);
            if open == "forward-file" {
                s.forward_as_attachment("demo-3".into(), cx);
            }
        }
        // the mail with outlook reactions; "reaction-note" also the card of a new one,
        // "reaction-bell" the bell open with it
        "reactions" | "reaction-note" | "reaction-bell" => {
            s.open_message("demo-2".into(), cx);
            if open != "reactions" {
                s.reaction_note(
                    "Ann Peeters",
                    Some(mail::reactions::ReactionKind::Like),
                    Some("ann.peeters@example.com".into()),
                    "demo-2",
                    "Office closed on Friday",
                    cx,
                );
                if open == "reaction-bell" {
                    s.bell.toasts.clear();
                    s.bell_panel = true;
                }
            }
        }
        // the newsletter with its Unsubscribe link, or the mail that asks a receipt
        "unsubscribe" | "receipt" | "receipt-other" => {
            let id = match open.as_str() {
                "unsubscribe" => "demo-7",
                "receipt" => "demo-3",
                _ => "demo-4",
            };
            s.open_message(id.into(), cx);
        }
        // through open_section below, it makes the search box of the settings too
        "settings" | "addons" | "colour-rules" | "storage" | "mailbox-storage" | "storage-kept" | "storage-cleanup" | "about"
        | "general-settings" | "calendar-settings" | "account-settings" => {}
        o if o.starts_with("section-") => {}
        "compose-rich" | "compose-preview" => {
            let body = "<h1>Sprint plan</h1><div>Hi team,</div><div><br></div>\
                <div>Here is the <span style=\"color:#c50f1f\"><b>updated</b></span> plan, see the \
                <span style=\"background-color:#ffff00\">highlighted</span> dates.</div>\
                <h2>Open points</h2><ul><li>Scope freeze on <b>Thursday</b></li>\
                <li>Estimates in the <a href=\"https://example.com/sheet\">sheet</a></li></ul>\
                <div style=\"margin-left:40px\"><i>Indented note: please review before Thursday.</i></div>\
                <ol><li>First</li><li>Second</li></ol>\
                <div style=\"text-align:center\"><span style=\"font-size:16pt;font-family:Georgia\">Thanks!</span></div>";
            let draft = mail::Draft {
                to: vec!["Ann <ann@example.com>".into()],
                subject: "Sprint plan".into(),
                body: body.into(),
                html: true,
                ..mail::Draft::default()
            };
            s.open_compose_with(mail::ComposeKind::New, Some((draft, None)), cx);
        }
        // a mail with a table, the Insert tab open
        // "dictate-help", "-paused", "-failed", "-model", "-getting", "-busy": the bar of it
        o if o.starts_with("dictate") => {
            let how = o.trim_start_matches("dictate").trim_start_matches('-').to_owned();
            // a made up assistant for the correct button, "-ask" "-fixing" "-nofix" use it
            s.settings.agents.profiles =
                vec![agents::AgentProfile { id: "demo".into(), name: "Helper".into(), command: "helper".into(), ..Default::default() }];
            s.settings.agents.chosen = Some("demo".into());
            s.settings.agents.enabled = true;
            s.settings.mail.speech_fix = matches!(how.as_str(), "ask" | "fixing" | "nofix");
            if how != "ask" {
                s.ai.allow("demo".into());
            }
            let draft = mail::Draft {
                to: vec!["Ann <ann@example.com>".into()],
                subject: "Planning for next week".into(),
                body: "<div>Hi Ann,</div><div><br></div><div>I looked at the planning this morning. We can start on Monday with the \
                    first part, and the estimates are ready on Wednesday.</div>"
                    .into(),
                html: true,
                ..mail::Draft::default()
            };
            s.open_compose_with(mail::ComposeKind::New, Some((draft, None)), cx);
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(std::time::Duration::from_millis(1500)).await;
                // not inside the update of the shell, the bar reads the settings of it
                let tab = this.update(cx, |s, _| s.compose_tabs.last().cloned()).ok().flatten();
                if let Some(tab) = tab {
                    tab.update(cx, |v, cx| v.demo_dictate(&how, cx));
                }
            })
            .detach();
        }
        "compose-table" => {
            let body = "<div>Hi Ann,</div><div><br></div><div>The plan for next week:</div>\
                <table style=\"border-collapse:collapse\"><tr><th>Day</th><th>Who</th><th>What</th></tr>\
                <tr><td>Monday</td><td>Ann</td><td>Scope freeze</td></tr>\
                <tr><td>Wednesday</td><td>Bart</td><td>Estimates in the <b>sheet</b></td></tr>\
                <tr><td>Friday</td><td>Team</td><td><ul><li>Demo</li><li>Retro</li></ul></td></tr></table>\
                <div>Greetings</div>";
            let draft = mail::Draft {
                to: vec!["Ann <ann@example.com>".into()],
                subject: "Plan".into(),
                body: body.into(),
                html: true,
                ..mail::Draft::default()
            };
            s.open_compose_with(mail::ComposeKind::New, Some((draft, None)), cx);
        }
        // a reply with many people on To and Cc, made-up names, the tokens wrap
        "compose-many" | "compose-many-window" => {
            if open == "compose-many-window" {
                s.settings.mail.compose_in_window = true;
            }
            let (to, cc) = crate::demo::many_recipients();
            let draft = mail::Draft {
                to,
                cc,
                subject: "RE: Container shipment for order 4711 / harbour planning".into(),
                body: "<div><br></div><div>Kind regards</div>".into(),
                html: true,
                ..mail::Draft::default()
            };
            s.open_compose_with(mail::ComposeKind::New, Some((draft, None)), cx);
        }
        // a mail merge with a made-up list, Send asks the question
        "compose-merge" => {
            let draft = mail::Draft {
                subject: "Invitation for {{First name}}".into(),
                body: "<div>Hi {{First name}},</div><div><br></div><div>You are welcome at our open day in \
                    {{Town}}.</div><div><br></div><div>Kind regards</div>"
                    .into(),
                html: true,
                ..mail::Draft::default()
            };
            let list = "First name;Last name;E-mail;Town\nAnn;Peeters;ann@example.com;Gent\n\
                Bob;Maes;bob@example.com;\nCarla;Jacobs;carla@example.com;Aalst\nDirk;Claes;not known;Gent\n";
            s.open_compose_with(mail::ComposeKind::New, Some((draft, None)), cx);
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(std::time::Duration::from_millis(1500)).await;
                let tab = this.update(cx, |s, _| s.compose_tabs.last().cloned()).ok().flatten();
                if let Some(tab) = tab {
                    tab.update(cx, |v, cx| {
                        v.set_merge("Open day.csv".into(), mail::merge::read_list(list.as_bytes()), cx);
                    });
                }
            })
            .detach();
        }
        // a picture in the text, --demo-picfx=b3;c0f6cbd;s;3d;r;z75 gives it a format
        "compose-picture" => {
            let fx = std::env::args()
                .find_map(|a| a.strip_prefix("--demo-picfx=").map(str::to_owned))
                .and_then(|v| richtext::ImageFx::from_attr(&v))
                .map(|f| format!(" data-kfx=\"{}\"", f.to_attr()))
                .unwrap_or_default();
            let body = format!(
                "<div>Hi Ann,</div><div><br></div><div>The view from the office today:</div>\
                 <div><img src=\"cid:demo-photo@kopermail\"{fx}></div><div><br></div>\
                 <div>Greetings</div>"
            );
            let draft = mail::Draft {
                to: vec!["Ann <ann@example.com>".into()],
                subject: "Picture".into(),
                body,
                html: true,
                attachments: vec![mail::Attachment {
                    name: "view.png".into(),
                    content_type: "image/png".into(),
                    bytes: crate::demo::sample_picture(),
                    inline_id: Some("demo-photo@kopermail".into()),
                }],
                ..mail::Draft::default()
            };
            s.open_compose_with(mail::ComposeKind::New, Some((draft, None)), cx);
        }
        // messy text with a picture and a quote under it, for the AI layout task
        "compose-layout" => {
            let body = "<div>Planning for the move</div><div>Hi team,</div>\
                <div>Next week we move to the new office. Please read this before Friday. \
                What you need to do: - pack your desk on Thursday - label every box with your \
                name - take your laptop home</div>\
                <div>The new office <img src=\"cid:demo-photo@kopermail\"> It is on the second \
                floor, next to the station.</div><div>Thanks, Sam</div>\
                <div><br></div><div>________________________________</div>\
                <div><b>From:</b> Ann</div><div><b>Subject:</b> Moving</div><div><br></div>\
                <div>When do we move? The quote stays as it is.</div>";
            let draft = mail::Draft {
                to: vec!["Team <team@example.com>".into()],
                subject: "RE: Moving".into(),
                body: body.into(),
                html: true,
                attachments: vec![mail::Attachment {
                    name: "office.png".into(),
                    content_type: "image/png".into(),
                    bytes: crate::demo::sample_picture(),
                    inline_id: Some("demo-photo@kopermail".into()),
                }],
                ..mail::Draft::default()
            };
            s.open_compose_with(mail::ComposeKind::New, Some((draft, None)), cx);
        }
        "multi" => {
            let ids: Vec<String> = s
                .visible_messages()
                .iter()
                .take(2)
                .map(|m| m.id.clone())
                .collect();
            for id in ids {
                s.click_message(id, true, false, cx);
            }
        }
        "autoreplies" | "signatures" | "mail-settings" => {}
        // Settings > Privacy with both switches on, the demo mails show their count
        "privacy" => {
            s.settings.privacy = ::settings::Privacy {
                block_trackers: true,
                clean_links: true,
                external_banner: true,
                ..::settings::Privacy::default()
            };
        }
        // Settings > AI assistants, with the AI switch on or off
        "agents" | "agents-off" | "agents-models" | "agents-form-cli" | "agents-form-api" => {
            s.settings.agents.enabled = open != "agents-off";
            crate::demo_more::run(s, &open, cx);
        }
        // a rule with the recipient conditions, to see it back in the list
        "rules" => {
            use mail::mailbox::{Rule, SentMe};
            s.forms.rules = Some(crate::mailbox_ui::RulesForm {
                list: vec![Rule {
                    id: "demo-rule".into(),
                    name: "Team mail".into(),
                    enabled: true,
                    sequence: 1,
                    sent_to: vec!["team@contoso.com".into()],
                    recipient_contains: vec!["contoso.com".into()],
                    me: SentMe::ToOrCc,
                    mark_read: true,
                    stop: true,
                    ..Rule::default()
                }],
                loaded: true,
                edit: None,
                local: false,
                account: s.active_id.clone(),
            });
        }
        // the lock screen, to look at it (no real pin: nothing unlocks it in the demo)
        "lock" => {
            s.settings.lock.pin_hash = Some("demo".into());
            s.lock_now(cx);
        }
        // the demo thread opened in the list, in the normal and in the column view
        "thread" | "columns-thread" => {
            if open == "columns-thread" {
                s.settings.list_columns.layout = ::settings::ListLayout::Columns;
                s.settings.mail.reading_pane = ::settings::ReadingPane::Bottom;
            }
            s.toggle_conversation("demo-thread", cx);
            if let Some(child) = s.conv_children.keys().find(|k| k.starts_with("demo-sent")) {
                s.open_message(child.clone(), cx);
            }
        }
        // the column view with the reading pane at the bottom, like outlook desktop
        "columns" | "columns-light" => {
            s.settings.list_columns.layout = ::settings::ListLayout::Columns;
            s.settings.mail.reading_pane = ::settings::ReadingPane::Bottom;
            if open == "columns-light" {
                s.update_settings(|st| st.appearance.shade = ::settings::Shade::Light, cx);
            }
            cx.notify();
        }
        // the floating ai card with an answer in it, to check its question field
        "ai-answer" => {
            if let Some(first) = s.visible_messages().first().map(|m| m.id.clone()) {
                s.open_message(first, cx);
            }
            s.settings.agents.panel = "floating".into();
            s.ai.open = true;
            s.ai.answer = Some(
                "**Summary**\n\nThe plan is ready. Add your estimates before Thursday.\n\n\
                 **Asked of you:** your estimate for the scope."
                    .into(),
            );
            cx.notify();
        }
        // an answer about found mails, with the rows that open them
        "ai-found" => {
            let hits = s.visible_messages().to_vec();
            let list = crate::search_ai::results_context("plan", &hits, |id| s.target_of(id)).mails;
            s.show_results(Some(hits));
            s.settings.agents.panel = "floating".into();
            s.ai.open = true;
            s.ai.show_found("Two mails are about it:\n\n1. **Planning** from the team lead [[1]]\n2. The migration window [[3]]", &list);
            cx.notify();
        }
        // a reply to a newsletter with a picture from the web: it comes along in the
        // quote (the demo makes the picture up, it never goes on the internet)
        "compose-web" => {
            if let Some(m) = s.visible_messages().first().cloned() {
                let body = outlook_core::MessageBody {
                    html: Some(
                        "<div><h2>Weekly deals</h2><p>Fresh this week:</p>\
                         <p><img src=\"https://news.example/banner.png\" width=\"480\"></p>\
                         <p>Only 17<sup>99</sup> euro, see you soon.</p>\
                         <img src=\"https://news.example/open.gif\" width=\"1\" height=\"1\"></div>"
                            .into(),
                    ),
                    ..crate::demo::body_for(&m)
                };
                if let Ok(mut st) = s.store.lock()
                    && let Err(e) = st.put_body(&body)
                {
                    tracing::warn!("demo body: {e}");
                }
                s.settings.mail.load_remote_images = true;
                s.open_message(m.id.clone(), cx);
                s.open_compose(mail::ComposeKind::Reply(m.id), cx);
            }
        }
        // the AI button in the status bar and the state dot: the panel closed, open, or
        // small with busy / an answer / an error; ai-off is the reader with AI switched off
        "ai-closed" | "ai-open" | "ai-busy" | "ai-done" | "ai-error" | "ai-off" => {
            if let Some(first) = s.visible_messages().first().map(|m| m.id.clone()) {
                s.open_message(first, cx);
            }
            // a made up assistant, never started in the demo
            s.settings.agents.profiles = vec![agents::AgentProfile {
                id: "demo".into(),
                name: "Helper".into(),
                command: "helper".into(),
                ..Default::default()
            }];
            s.settings.agents.chosen = Some("demo".into());
            s.settings.agents.panel = "button".into();
            s.settings.agents.enabled = open != "ai-off";
            s.ai.open = open != "ai-closed";
            s.settings.agents.panel_small = matches!(open.as_str(), "ai-busy" | "ai-done" | "ai-error");
            match open.as_str() {
                "ai-busy" => {
                    s.ai.busy = true;
                    s.ai.started = Some(std::time::Instant::now());
                }
                "ai-done" => s.ai.answer = Some("**Summary**\n\nThe plan is ready.".into()),
                "ai-error" => s.ai.error = Some("The assistant did not answer".into()),
                _ => {}
            }
            cx.notify();
        }
        // the ai panel at the side of a mail, as "Always right" does it
        "ai-right" | "ai-float" | "ai-pill" => {
            if let Some(first) = s.visible_messages().first().map(|m| m.id.clone()) {
                s.open_message(first, cx);
            }
            s.settings.agents.panel = match open.as_str() {
                "ai-right" => "right",
                _ => "floating",
            }
            .into();
            s.settings.agents.panel_small = open == "ai-pill";
            // "right" shows without the button, as a fresh start has it
            s.ai.open = open != "ai-right";
            cx.notify();
        }
        // the calendar with the ai only on the button, with or without an open event
        "calendar" | "calendar-event" => {
            s.settings.agents.panel = "button".into();
            s.open_calendar(cx);
            if open == "calendar-event" {
                s.cal.open = s.cal.all.first().map(|e| e.id.clone());
            }
            cx.notify();
        }
        // a busy made-up week, in the week, work week or day view
        "calendar-busy" | "calendar-busy-ww" | "calendar-busy-day" => {
            s.settings.agents.panel = "button".into();
            s.cal.mode_restored = true;
            s.cal.mode = match open.as_str() {
                "calendar-busy-ww" => crate::calendar::CalMode::WorkWeek,
                "calendar-busy-day" => crate::calendar::CalMode::Day,
                _ => crate::calendar::CalMode::Week,
            };
            s.cal.all = crate::demo_cal::busy_week(chrono::Local::now().date_naive());
            s.open_calendar(cx);
            cx.notify();
        }
        // the statistics page, made-up numbers (stats-light in the light theme)
        "stats" | "stats-light" => {
            if open == "stats-light" {
                s.update_settings(|st| st.appearance.shade = ::settings::Shade::Light, cx);
            }
            s.open_stats(cx);
        }
        // the empty, new and busy states of that page
        "stats-empty" | "stats-new" | "stats-loading" => {
            s.open_stats(cx);
            s.stats_demo_state(&open);
            cx.notify();
        }
        // the keyboard shortcuts page, opened with the window in demo_more
        o if o.starts_with("shortcuts") => {}
        other if crate::caldav::demo::run(s, other, cx) => {}
        other if crate::pst::demo::run(s, other, cx) => {}
        other if crate::demo_more::run(s, other, cx) => {}
        other if crate::demo_stress::run(s, other, cx) => {}
        other if crate::demo_pictures::run(s, other, cx) => {}
        other if crate::demo_docs::run(s, other, cx) => {}
        other if crate::settings::gateway_demo::run(s, other, cx) => {}
        // a mail the server refused, its card with Open again and Retry
        "outbox-refused" => s.demo_refused(cx),
        "merge-run" => s.demo_merge_run(),
        "outbox-drawing" => s.demo_outbox_drawing(cx),
        // drafts kept on this computer, the row in the folder pane and its panel open
        "local-drafts" => s.demo_local_drafts(3, cx),
        "local-drafts-1" => s.demo_local_drafts(1, cx),
        "local-drafts-12" => s.demo_local_drafts(12, cx),
        // the welcome popup of a new install, which account first
        "onboarding" => s.onboarding = true,
        // an imap account with Focused/Other and rules that run here
        o if crate::demo_local::MODES.contains(&o) => crate::demo_local::setup(s, o, cx),
        _ => tracing::warn!("unknown --demo-open value"),
    });
    crate::demo_more::with_window(shell, &open, cx);
    crate::caldav::demo::with_window(shell, &open, cx);
    crate::settings::gateway_demo::with_window(shell, &open, cx);
    crate::demo_local::with_window(shell, &open, cx);
    let section = match open.as_str() {
        "settings" => settings::Section::Appearance,
        "general-settings" => settings::Section::General,
        "calendar-settings" => settings::Section::Calendar,
        "calendar-local" | "section-dav" => settings::Section::DavAccounts,
        "account-settings" => settings::Section::Account,
        "storage" => settings::Section::Storage,
        "mailbox-storage" => settings::Section::MailboxStorage,
        "addons" => settings::Section::Addons,
        "colour-rules" => settings::Section::ColourRules,
        "storage-kept" => settings::Section::StorageOffline,
        "storage-cleanup" => settings::Section::StorageCleanup,
        "about" => settings::Section::About,
        "rules" => settings::Section::Rules,
        "privacy" => settings::Section::Privacy,
        "send-from" => settings::Section::Account,
        "autoreplies" => settings::Section::AutoReplies,
        "signatures" => settings::Section::Signatures,
        "mail-settings" => settings::Section::Mail,
        "dict-picker" | "section-compose" | "speech-getting" => settings::Section::Compose,
        "section-sync" => settings::Section::Sync,
        "section-translate" => settings::Section::Translate,
        "agents" | "agents-off" | "agents-langs" | "agents-models" | "agents-form-cli"
        | "agents-form-api" => settings::Section::Agents,
        "smime-settings" => settings::Section::Encryption,
        // the rest of the pages, so a visual check can see every page
        "section-notifications" => settings::Section::Notifications,
        "section-pgp" => settings::Section::Encryption,
        "section-regional" => settings::Section::Regional,
        "section-lock" => settings::Section::Lock,
        "section-shortcuts" => settings::Section::Shortcuts,
        "section-todo" => settings::Section::Todo,
        "section-mcp" => settings::Section::Mcp,
        "section-gateway" => settings::Section::Gateway,
        "section-developer" => settings::Section::Developer,
        "section-help" => settings::Section::Help,
        _ => return,
    };
    let handle = shell.read(cx).main_window;
    let shell = shell.clone();
    let _ = handle.update(cx, |_, window, cx| {
        shell.update(cx, |s, cx| {
            s.open_section(section, window, cx);
            if section == settings::Section::Rules {
                s.edit_rule(None, window, cx);
            }
            if open == "speech-getting" {
                s.speech_get = Some(crate::speech_get::SpeechGet::fake(dictate::models::by_id("base")));
            }
            if open == "dict-picker" {
                s.open_dict_picker(window, cx);
            }
            if open.starts_with("agents-form") {
                crate::demo_more::agents_form(s, open == "agents-form-api", window, cx);
            }
        });
    });
}
