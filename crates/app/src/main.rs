// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

// windows: a window app, no console window next to it (closing that one killed the
// app). Debug builds keep the console for the log, the `console` feature too (test
// builds from windows-test.yml, to see if the browser start depends on it)
#![cfg_attr(
    all(windows, not(debug_assertions), not(feature = "console")),
    windows_subsystem = "windows"
)]

extern crate gpui_kit as gpui;

mod account_edit;
mod app_menu;
mod account_groups;
mod att_actions;
mod att_cards;
mod autostart;
mod hidden_folders;
mod single_instance;
mod hover_card;
mod hover_dir;
mod hover_parts;
mod presence_dots;
mod mem_trim;
mod mem_log;
mod image_release;
mod picviewer;
mod docviewer;
mod demo_docs;
mod mbox_export;
mod mail_import;
mod backup;
mod demo_pictures;
mod account_menu;
mod account_pick;
mod all_inboxes_older;
mod accounts;
mod auto_sync;
mod perf;
mod gateway;
mod lock_guard;
mod keymap;
mod actions;
mod ai;
mod archive;
mod pst;
mod bell;
mod bell_panel;
mod caldav;
mod calendar;
mod chrome;
mod clip;
mod compose;
mod compose_tabs;
mod demo;
mod demo_accounts;
mod demo_groups;
mod demo_local;
mod demo_cal;
mod demo_more;
mod devlog;
mod emoji_font_get;
mod emoji_look;
mod update_check;
mod dialog;
mod drive;
mod drive_browse;
mod drive_view;
mod editor;
mod folder_labels;
mod imap_form;
mod google_signin;
mod pop_fields;
mod server_session;
mod invite;
mod invite_popup;
mod langs;
mod list_view;
mod block_sender;
mod ignore_conversation;
mod imap_push;
mod sender_safety;
mod local_rules;
mod eml_open;
mod file_assoc;
mod mailto;
// on linux only for its tests, there the socket is used
#[cfg_attr(target_os = "linux", allow(dead_code))]
mod mailto_inbox;
mod note_buttons;
mod note_icon;
mod teams_app;
#[cfg(target_os = "linux")]
mod note_bus;
mod badge;
mod badge_win;
mod rules_run;
mod link;
mod lock;
mod lock_pattern;
mod mail_attach;
mod mail_ops;
mod folder_look;
mod mailbox_storage;
mod self_update;
mod mark_many;
mod no_account;
mod mail_view;
mod mail_zoom;
mod render_pool;
mod mail_tabs;
mod mail_window;
mod mail_window_bar;
mod modal;
mod onboarding;
mod search_ai;
mod search_folders;
mod search_ops;
mod search_run;
mod mailbox_ui;
mod org;
mod outbox;
mod outbox_panel;
mod local_drafts;
mod local_drafts_panel;
mod outbox_notice;
mod pending;
mod pending_bar;
mod pending_panel;
mod people;
mod pgp_mine;
mod pgp_ui;
mod demo_smime;
mod demo_stress;
mod demo_todo;
mod smime_store;
mod smime_ui;
mod print;
mod quick_steps;
mod reactions_note;
mod receipt;
mod remind;
mod reply_remind;
mod ribbon;
mod settings;
mod spell;
mod spell_get;
mod spell_offers;
mod spell_ui;
mod state;
mod stats;
mod offline;
mod storage;
mod sync;
mod theme;
mod theme_dates;
mod theme_files;
mod colour_rules;
mod tips;
mod translate_api;
mod translate_view;
mod tvars;
mod todo;
mod todo_view;
mod tray;
mod ui;
mod unsubscribe;
mod undo;
mod views;

use std::sync::Arc;

use anyhow::{Context as _, Result};
use gpui::{
    App, AppContext as _, Application, Bounds, WindowBounds, WindowOptions, px,
    size,
};

use crate::state::{CacheInfo, Paths, Shell};

const WINDOW: (f32, f32) = (1440.0, 900.0);
const WINDOW_MIN: (f32, f32) = (900.0, 560.0);

fn paths() -> Result<Paths> {
    let dirs = ::settings::project_dirs()?;
    let data = dirs.data_dir();
    std::fs::create_dir_all(data).context("cannot create data dir")?;
    Ok(Paths {
        settings: ::settings::default_path()?,
        profile: data.join("browser-profile"),
        database: data.join("mail.db"),
        mcp_token: dirs.config_dir().join("mcp-token"),
        cache_key: dirs.config_dir().join("cache.key"),
    })
}

/// --demo: in-memory made-up mailbox, no session, the real cache is not touched.
/// Otherwise the encrypted cache, with the key from the system keyring.
fn open_store(paths: &Paths, demo: bool) -> Result<(store::Store, CacheInfo)> {
    if demo {
        let mut s = store::Store::open_in_memory()?;
        demo::seed(&mut s, chrono::Utc::now().timestamp())?;
        demo_docs::seed(&mut s);
        let info = CacheInfo {
            encrypted: false,
            key_in_file: false,
            note: "Demo: in memory, nothing on disk".into(),
        };
        return Ok((s, info));
    }
    // before the tokio runtime exists, the keyring backend blocks
    let (key, source) = vault::cache_key(&paths.cache_key).context("cannot get the cache key")?;
    let (store, replaced) = store::Store::open_encrypted(&paths.database, key.hex())
        .context("cannot open the encrypted mail cache")?;
    if replaced {
        tracing::info!("the old unencrypted cache was removed, the next sync fills the new one");
    }
    let info = CacheInfo {
        encrypted: true,
        key_in_file: source == vault::KeySource::KeyFile,
        note: format!("Encrypted with SQLCipher, key in the {}", source.label()),
    };
    Ok((store, info))
}

/// --demo-open=reader|compose|settings, to look at one screen without clicking.
fn demo_open(shell: &gpui::Entity<Shell>, cx: &mut App) {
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
        // Settings > Agents, with the AI switch on or off
        "agents" | "agents-off" => {
            s.settings.agents.enabled = open == "agents";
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
        "dict-picker" | "section-compose" => settings::Section::Compose,
        "section-sync" => settings::Section::SyncTranslate,
        "agents" | "agents-off" | "agents-langs" => settings::Section::Agents,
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
            if open == "dict-picker" {
                s.open_dict_picker(window, cx);
            }
        });
    });
}

/// Closed to the tray: the main window is gone, the app keeps running (the tray holds
/// the main state). Then the last window closing is no reason to quit.
static IN_TRAY: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// The tray icon is there: only then a close can go to the tray.
static TRAY_UP: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

fn main_window_options(cx: &App, system_bar: bool) -> WindowOptions {
    let bounds = Bounds::centered(None, size(px(WINDOW.0), px(WINDOW.1)), cx);
    chrome::window_options(
        WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            window_min_size: Some(size(px(WINDOW_MIN.0), px(WINDOW_MIN.1))),
            app_id: Some(::settings::APP_NAME.into()),
            ..Default::default()
        },
        ::settings::DISPLAY_NAME.into(),
        system_bar,
    )
}

/// The close button of our own title bar (linux), does what the close of the window
/// manager does: to the tray when that is set.
pub(crate) fn close_main_window(close_to_tray: bool, window: &mut gpui::Window) {
    let to_tray = close_to_tray && TRAY_UP.load(std::sync::atomic::Ordering::Relaxed);
    IN_TRAY.store(to_tray, std::sync::atomic::Ordering::Relaxed);
    if to_tray {
        tracing::info!("main window closed to the tray");
    }
    window.remove_window();
}

/// The close button of the main window: with "close to tray" the window really
/// closes (gone from the taskbar too), the app goes on in the tray.
fn watch_close(shell: &gpui::Entity<Shell>, cx: &mut App) {
    let handle = shell.read(cx).main_window;
    let keep = shell.clone();
    let _ = handle.update(cx, |_, window, cx| {
        window.on_window_should_close(cx, move |_, cx| {
            let to_tray = keep.read(cx).settings.general.close_to_tray;
            IN_TRAY.store(to_tray, std::sync::atomic::Ordering::Relaxed);
            if to_tray {
                tracing::info!("main window closed to the tray");
            }
            true
        });
    });
}

/// The tray icon and the loop that answers its menu.
fn start_tray(shell: &gpui::Entity<Shell>, cx: &mut App) {
    let Some(tray) = tray::Tray::new() else {
        return;
    };
    TRAY_UP.store(true, std::sync::atomic::Ordering::Relaxed);
    watch_close(shell, cx);
    listen_tray(tray, shell.clone(), cx);
}

/// Linux: a own thread waits blocking on the tray, the ui wakes only when a command
/// comes in. No timer that ticks for nothing anymore.
#[cfg(target_os = "linux")]
fn listen_tray(tray: tray::Tray, shell: gpui::Entity<Shell>, cx: &mut App) {
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    let started = std::thread::Builder::new()
        .name("tray".into())
        .spawn(move || {
            // the tray lives in this thread, dropping it would remove the icon
            while let Some(command) = tray.next() {
                if tx.send(command).is_err() {
                    break;
                }
            }
        });
    if let Err(e) = started {
        tracing::warn!("no tray thread: {e}");
        return;
    }
    cx.spawn(async move |cx| {
        while let Some(command) = rx.recv().await {
            cx.update(|cx| tray_command(&shell, command, cx));
        }
    })
    .detach();
}

/// Windows/mac: the tray-icon crate needs the main thread loop, so a slow poll there.
#[cfg(not(target_os = "linux"))]
fn listen_tray(tray: tray::Tray, shell: gpui::Entity<Shell>, cx: &mut App) {
    cx.spawn(async move |cx| {
        loop {
            cx.background_executor()
                .timer(std::time::Duration::from_millis(250))
                .await;
            for command in tray.poll() {
                cx.update(|cx| tray_command(&shell, command, cx));
            }
        }
    })
    .detach();
}

/// The main window back: brought forward when it is there, made anew around the same
/// main state (accounts, open mail, tabs) when it was closed to the tray.
pub(crate) fn show_main_window(shell: &gpui::Entity<Shell>, cx: &mut App) {
    let handle = shell.read(cx).main_window;
    if handle
        .update(cx, |_, window, _| window.activate_window())
        .is_ok()
    {
        return;
    }
    let view = shell.clone();
    let system_bar = shell.read(cx).settings.appearance.system_title_bar;
    match gpui_kit::open_window(main_window_options(cx, system_bar), cx, move |_, _| view) {
        Ok((new_handle, _)) => {
            IN_TRAY.store(false, std::sync::atomic::Ordering::Relaxed);
            shell.update(cx, |s, cx| {
                s.main_window = new_handle;
                cx.notify();
            });
            watch_close(shell, cx);
        }
        Err(e) => tracing::warn!("cannot open the main window again: {e:#}"),
    }
}

/// Email links of other programs while we run: the window comes up with a new mail.
fn listen_mailto(
    shell: &gpui::Entity<Shell>,
    from_os: Option<tokio::sync::mpsc::Receiver<String>>,
    cx: &mut App,
) {
    // a second start, and on the mac the system itself (a double click in Finder)
    for links in [mailto::listen(), from_os].into_iter().flatten() {
        handle_links(shell, links, cx);
    }
}

fn handle_links(shell: &gpui::Entity<Shell>, mut links: tokio::sync::mpsc::Receiver<String>, cx: &mut App) {
    let shell = shell.clone();
    cx.spawn(async move |cx| {
        while let Some(link) = links.recv().await {
            cx.update(|cx| {
                show_main_window(&shell, cx);
                shell.update(cx, |s, cx| match eml_open::path_of_link(&link) {
                    Some(path) => s.open_eml_path(path, cx),
                    None => s.open_mailto(&link, cx),
                });
            });
        }
    })
    .detach();
}

fn tray_command(shell: &gpui::Entity<Shell>, command: tray::TrayCommand, cx: &mut App) {
    match command {
        tray::TrayCommand::Open => show_main_window(shell, cx),
        tray::TrayCommand::NewMail => {
            show_main_window(shell, cx);
            shell.update(cx, |s, cx| s.open_compose(mail::ComposeKind::New, cx));
        }
        tray::TrayCommand::Sync => {
            shell.update(cx, |s, cx| s.start_sync(std::time::Duration::ZERO, cx));
        }
        tray::TrayCommand::Quit => cx.quit(),
    }
}

/// The vulkan layer of Lossless Scaling (lsfg-vk) loads itself into every vulkan program
/// and wakes a thread 10 times a second; a mail window has nothing to gain from frame
/// generation. Only that one layer is left out, by name, and only when the user did not
/// set the loader variable himself. Runs first in main, before any thread exists.
fn skip_frame_generation_layer() {
    #[cfg(target_os = "linux")]
    {
        const VAR: &str = "VK_LOADER_LAYERS_DISABLE";
        if std::env::var_os(VAR).is_none() {
            // SAFETY: called at the very start of main, the process has one thread yet,
            // nobody reads the environment at the same time
            unsafe { std::env::set_var(VAR, "VK_LAYER_LS_frame_generation") };
        }
    }
}

/// Windows: a window app has no console, `--version` from cmd prints in the console
/// it was started from.
fn attach_parent_console() {
    #[cfg(windows)]
    // SAFETY: plain win32 call, it only ties this process to the console of its parent
    unsafe {
        use windows_sys::Win32::System::Console::{ATTACH_PARENT_PROCESS, AttachConsole};
        AttachConsole(ATTACH_PARENT_PROCESS);
    }
}

fn main() -> Result<()> {
    // the PDF preview runs in this binary started again as a worker: before any
    // window, log or setting, it only talks over stdin and stdout
    if std::env::args_os().nth(1).is_some_and(|a| a == docpreview::WORKER_ARG) {
        std::process::exit(docpreview::run_worker());
    }
    // the windows installer starts the exe with its own hook arguments, those end
    // here; a exe from the zip is not installed and goes on as always. At a uninstall
    // "start at login" goes too, else the Run key points to a exe that is gone
    #[cfg(windows)]
    velopack::VelopackApp::build()
        // not at a start: a second start would update under a running copy, it goes
        // in at the close (self_update.rs)
        .set_auto_apply_on_startup(false)
        .on_before_uninstall_fast_callback(|_| {
            let _ = autostart::set(false);
        })
        .run();
    perf::start();
    // only print, no window and no second browser on the profile of the running one
    if std::env::args().any(|a| a == "--version" || a == "-V") {
        attach_parent_console();
        println!("kopermail {}", env!("CARGO_PKG_VERSION"));
        return Ok(());
    }
    skip_frame_generation_layer();
    let demo = std::env::args().any(|a| a == "--demo");
    // a email link of another program: to the copy that runs already, when there is one
    let mailto = mailto::from_args(std::env::args());
    if let Some(link) = mailto.as_deref().filter(|_| !demo)
        && mailto::hand_over(link)
    {
        return Ok(());
    }
    // an .eml from the file manager: the same way to a running copy
    let eml = eml_open::from_args(std::env::args());
    if let Some(path) = eml.as_deref().filter(|_| !demo)
        && mailto::hand_over(&eml_open::link_of(path))
    {
        return Ok(());
    }
    // the dark question of the desktop is a process (busctl), ask it now in the back
    theme::warm_up_desktop_dark();
    // macOS: the notifications come from Kopermail, not from Finder. Only inside
    // the .app: set_application swizzles the bundle id of the main bundle, then gpui
    // thinks a loose binary has a bundle and UNUserNotificationCenter throws (crash)
    #[cfg(target_os = "macos")]
    if runs_from_app_bundle()
        && let Err(e) = notify_rust::set_application("io.github.bschelst.Kopermail")
    {
        eprintln!("notifications keep the default app: {e:?}");
    }
    ::settings::migrate_old_dirs();
    let paths = paths()?;
    // one window app per user, the lock lives till the end of main
    let _instance = if demo {
        None
    } else {
        let dir = paths.database.parent().unwrap_or(std::path::Path::new("."));
        match single_instance::claim(dir) {
            Ok(single_instance::Claim::Mine(lock)) => Some(lock),
            Ok(single_instance::Claim::Taken) => {
                single_instance::tell_it_runs();
                return Ok(());
            }
            // a lock that does not work (odd file system) does not stop the start
            Err(e) => {
                eprintln!("no single instance lock: {e}");
                None
            }
        }
    };
    // the drivers load while the settings and the mail are read, the window needs them
    #[cfg(target_os = "linux")]
    gpui_wgpu::WgpuContext::warm_up();
    // the demo never reads or writes the real settings: no real pin, name or accounts
    let mut settings = if demo {
        let mut s = ::settings::Settings::default();
        // a made-up address, else the labels read "your account" in lower case
        s.general.account = Some("you@example.com".into());
        // --demo-open=send-from: an other From address on the account
        if std::env::args().any(|a| a == "--demo-open=send-from") {
            s.mail.send_from.insert(
                crate::accounts::PRIMARY.to_owned(),
                vec!["Info desk <info@example.com>".into(), "sales@example.com".into()],
            );
        }
        // --demo-light: the light look, to check screens without the system theme
        if let Some(n) = std::env::args().find_map(|a| a.strip_prefix("--demo-font=")?.parse::<f32>().ok()) {
            s.appearance.font_size = n.clamp(::settings::MIN_FONT_SIZE, ::settings::MAX_FONT_SIZE);
        }
        if std::env::args().any(|a| a == "--demo-light") {
            s.appearance.shade = ::settings::Shade::Light;
        }
        // --demo-system-bar: the title bar of the desktop, the fallback setting
        if std::env::args().any(|a| a == "--demo-system-bar") {
            s.appearance.system_title_bar = true;
        }
        // --demo-emoji-mono: the black and white emoji, the demo keeps no settings
        if std::env::args().any(|a| a == "--demo-emoji-mono") {
            s.appearance.emoji.style = ::settings::EmojiStyle::Mono;
        }
        // --demo-theme=<id>: a installed theme on, for the gallery pictures of a theme
        if let Some(id) = std::env::args().find_map(|a| a.strip_prefix("--demo-theme=").map(str::to_owned)) {
            s.appearance.theme = ::settings::theme_id(&id).filter(|t| *t == id);
        }
        s
    } else {
        ::settings::load(&paths.settings)
    };
    let log_dir = paths
        .database
        .parent()
        .map(devlog::log_dir)
        .unwrap_or_default();
    devlog::init(
        settings.developer.level(),
        settings.developer.log_to_file,
        &log_dir,
    );
    // left overs of a import that was killed, wiped on a own thread
    if !demo && let Ok(dirs) = ::settings::project_dirs() {
        mail_import::wipe_tmp_at_start(dirs.data_dir());
    }
    // the proxy before any client or browser is made
    netproxy::set(settings.general.proxy());
    // the lock is not taken from the file alone, the keyring copy wins (after the log
    // is up, so a changed file shows in it)
    if !demo {
        lock_guard::enforce(&paths.settings, &mut settings);
    }
    // a crash lands in the log with where it happened, not only on the terminal
    let default_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let trace = std::backtrace::Backtrace::force_capture();
        tracing::error!("crash: {info}\n{trace}");
        default_hook(info);
    }));
    compose::set_dark_page(settings.mail.compose_dark_page);
    spell::set_enabled(
        settings.mail.spell_check,
        spell::wanted(&settings.mail.spell_languages),
        settings.mail.own_words.clone(),
    );
    perf::step("settings and spelling");
    mem_trim::start();
    let (store, cache_info) = open_store(&paths, demo)?;
    perf::step("store open");
    // the session and the mcp server need tokio, gpui has its own executor
    let rt = Arc::new(
        tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .worker_threads(2)
            .build()?,
    );

    let mut boot = Some((settings, paths, store, cache_info, rt));
    // before the platform, that one starts to read the fonts. Only linux reads them itself
    if cfg!(target_os = "linux")
        && let Ok(dirs) = ::settings::project_dirs()
    {
        gpui::set_font_index_file(dirs.cache_dir().join("fonts.idx"));
    }
    let application = Application::with_platform(gpui_kit::platform::current_platform(false));
    perf::step("platform");
    // macOS gives files and mail links of Finder or other programs as a event, not
    // as arguments; also at the start. They wait here till the window is there
    let (os_tx, os_rx) = tokio::sync::mpsc::channel::<String>(16);
    let mut os_rx = (!demo).then_some(os_rx);
    // macOS: the Dock icon clicked while the window sits in the tray
    application.on_reopen(app_menu::reopen);
    application.on_open_urls(move |urls| {
        for link in urls.iter().filter_map(|u| mailto::link_of_url(u)) {
            match os_tx.try_send(link) {
                Ok(()) => {}
                Err(tokio::sync::mpsc::error::TrySendError::Full(_)) => {
                    tracing::warn!("too many files or links at once, one dropped");
                }
                // the demo listens to nothing
                Err(tokio::sync::mpsc::error::TrySendError::Closed(_)) => {}
            }
        }
    });
    application
        .with_assets(gpui_kit::assets::AllAssets)
        .run(move |cx: &mut App| {
            let Some((settings, paths, store, cache_info, rt)) = boot.take() else {
                return;
            };
            perf::step("run");
            gpui_kit::init(cx);
            perf::step("kit");
            // the kit follows "hide scroll bars automaticaly" of windows 11 (on by default):
            // then a bar only came while scrolling, a long page looked like it had no more.
            // On hover, as on linux, on every system
            gpui_kit::component::Theme::set_scrollbar_mode(
                gpui_kit::component::scroll::ScrollbarMode::Hover,
                cx,
            );
            // every key is timed to the frame that shows it, bound keys too
            cx.intercept_keystrokes(|_, _, _| perf::mark("key")).detach();
            // all own keys, after the kit made its ones
            keymap::init(&settings.shortcuts, cx);
            perf::step("keys");
            let options = main_window_options(cx, settings.appearance.system_title_bar);
            perf::step("app up");
            let opened = gpui_kit::open_window(options, cx, move |window, cx| {
                perf::step("window up");
                // the emoji font, before any text is laid out. Not earlier: it needs the
                // names of all fonts, the scan of those runs while the window opens
                emoji_look::apply_at_start(settings.appearance.emoji, cx);
                perf::step("emoji");
                theme::apply(&settings.appearance, window.appearance(), cx);
                perf::step("theme");
                let shell = cx.new(|cx| Shell::new(settings, paths, store, cache_info, rt, demo, window, cx));
                perf::step("shell made");
                shell
            });
            perf::step("window made");
            let shell = match opened {
                Ok((_, shell)) => shell,
                Err(e) => {
                    tracing::error!("cannot open window: {e:#}");
                    cx.quit();
                    return;
                }
            };
            if demo {
                shell.update(cx, |s, _| s.invites.extend(demo::list_extras()));
                demo_open(&shell, cx);
                perf::step("demo filled");
            } else {
                // signed in before: start hidden with the saved profile, a window only
                // comes when microsoft asks for a sign-in
                let profile = shell.read(cx).paths.profile.clone();
                if profile.exists() {
                    shell.update(cx, |s, cx| s.start_session(cx));
                }
                // the other accounts sync beside it
                shell.update(cx, |s, cx| {
                    // mails that waited in the outbox of the open account from before
                    let id = s.active_id.clone();
                    s.start_quota_checks(cx);
                    s.load_outbox(&id, cx);
                    s.load_pending(&id, cx);
                    s.load_local_drafts(&id, cx);
                    s.start_other_accounts(cx);
                    s.start_dav(cx);
                    // the newest mails drawn from the cache right away, not only after the
                    // first sync (the session can take a while, the first clicks waited)
                    s.predraw_recent(cx);
                });
                // the one pgp key of older versions goes to its account, once
                shell.update(cx, |s, cx| s.pgp_migrate(cx));
                // a new install asks which account first, no microsoft sign-in by default
                shell.update(cx, |s, cx| s.start_onboarding(cx));
            }
            // locked at start when set, and the idle check for the auto lock
            shell.update(cx, |s, cx| s.start_lock(cx));
            start_tray(&shell, cx);
            // the menu bar of the mac (Cmd-Q, Settings), the actions on every system
            app_menu::install(&shell, cx);
            if !demo {
                badge::start(&shell, cx);
                teams_app::warm_up();
                // windows: a .eml registration of before points to this exe again
                let _ = std::thread::Builder::new()
                    .name("file-assoc".into())
                    .spawn(file_assoc::refresh);
                listen_mailto(&shell, os_rx.take(), cx);
            }
            if let Some(link) = mailto.clone() {
                shell.update(cx, |s, cx| s.open_mailto(&link, cx));
            }
            if let Some(path) = eml.clone() {
                shell.update(cx, |s, cx| s.open_eml_path(path, cx));
            }
            cx.on_window_closed(|cx, _| {
                // closed to the tray: the app goes on, Quit is in the tray menu
                let in_tray = IN_TRAY.load(std::sync::atomic::Ordering::Relaxed);
                if cx.windows().is_empty() && !in_tray {
                    cx.quit();
                }
            })
            .detach();
            cx.activate(true);
        });
    Ok(())
}

/// True when the binary sits in Something.app/Contents/MacOS, so it has a real bundle
#[cfg(target_os = "macos")]
fn runs_from_app_bundle() -> bool {
    std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(std::path::Path::to_path_buf))
        .is_some_and(|dir| {
            dir.ends_with("Contents/MacOS")
                && dir
                    .parent()
                    .and_then(std::path::Path::parent)
                    .and_then(|app| app.extension())
                    .is_some_and(|ext| ext == "app")
        })
}
