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

mod demo_start;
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
mod sender_online;
mod sender_verify;
mod protected_mail;
mod invite_popup;
mod propose;
mod langs;
mod list_view;
mod block_sender;
mod ignore_conversation;
mod imap_push;
mod sender_safety;
mod junk_filter;
mod local_rules;
mod eml_open;
mod erase_later;
mod file_assoc;
mod mailto;
// on linux only for its tests, there the socket is used
#[cfg_attr(target_os = "linux", allow(dead_code))]
mod mailto_inbox;
mod new_senders;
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
mod search_gone;
mod search_run;
mod session_lost;
mod row_owner;
mod twins;
mod mailbox_ui;
mod org;
mod open_files;
mod outbox;
mod outbox_panel;
mod local_drafts;
mod local_drafts_panel;
mod outbox_notice;
mod on_the_way;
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
mod read_clicks;
mod receipt;
mod remind;
mod reply_remind;
mod ribbon;
mod settings;
mod spell;
mod speech_get;
mod speech_ui;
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
mod sel_translate;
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
mod window_place;

use demo_start::demo_open;
use std::sync::Arc;

use anyhow::{Context as _, Result};
use gpui::{
    App, AppContext as _, Application, WindowOptions, px, size,
};

use crate::state::{CacheInfo, Paths, Shell};

const WINDOW: (f32, f32) = (1440.0, 900.0);
const WINDOW_MIN: (f32, f32) = (900.0, 560.0);

fn paths() -> Result<Paths> {
    let dirs = ::settings::project_dirs()?;
    let data = &::settings::data_dir()?;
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
            note: lang::tr!("Demo: in memory, nothing on disk").into(),
        };
        return Ok((s, info));
    }
    // before the tokio runtime exists, the keyring backend blocks
    let (key, source) = vault::cache_key(&paths.cache_key).context("cannot get the cache key")?;
    // the old cache of a removed account could not be deleted yet: it may not show again
    if accounts::remove_first::removal_open(&paths.database) {
        let info = CacheInfo {
            encrypted: false,
            key_in_file: source == vault::KeySource::KeyFile,
            note: lang::tr!("In memory, the removed account is not cleaned up yet").into(),
        };
        return Ok((store::Store::open_in_memory()?, info));
    }
    let (store, replaced) = store::Store::open_encrypted(&paths.database, key.hex())
        .context("cannot open the encrypted mail cache")?;
    if replaced {
        tracing::info!("the old unencrypted cache was removed, the next sync fills the new one");
    }
    let info = CacheInfo {
        encrypted: true,
        key_in_file: source == vault::KeySource::KeyFile,
        note: match source {
            vault::KeySource::Keyring => {
                lang::tr!("Encrypted with SQLCipher, key in the system keyring")
            }
            vault::KeySource::KeyFile => lang::tr!(
                "Encrypted with SQLCipher, key in the key file (no keyring found, less safe)"
            ),
        }
        .into(),
    };
    Ok((store, info))
}

/// Closed to the tray: the main window is gone, the app keeps running (the tray holds
/// the main state). Then the last window closing is no reason to quit.
static IN_TRAY: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// The tray icon is there: only then a close can go to the tray.
static TRAY_UP: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

fn main_window_options(cx: &App, system_bar: bool) -> WindowOptions {
    let (bounds, display_id) = window_place::main_bounds(WINDOW, WINDOW_MIN, cx);
    chrome::window_options(
        WindowOptions {
            window_bounds: Some(bounds),
            display_id,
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
pub(crate) fn close_main_window(close_to_tray: bool, window: &mut gpui::Window, cx: &App) {
    window_place::closing(window, cx);
    let to_tray = close_to_tray && TRAY_UP.load(std::sync::atomic::Ordering::Relaxed);
    IN_TRAY.store(to_tray, std::sync::atomic::Ordering::Relaxed);
    if to_tray {
        tracing::info!("main window closed to the tray");
    }
    window.remove_window();
}

/// The close button of the main window: with "close to tray" the window really
/// closes (gone from the taskbar too), the app goes on in the tray. Its size and place
/// are kept from now on.
fn watch_main_window(shell: &gpui::Entity<Shell>, cx: &mut App) {
    let handle = shell.read(cx).main_window;
    let keep = shell.clone();
    let _ = handle.update(cx, |_, window, cx| {
        window_place::settle_size(window);
        window.on_window_should_close(cx, move |window, cx| {
            window_place::closing(window, cx);
            let to_tray = keep.read(cx).settings.general.close_to_tray
                && TRAY_UP.load(std::sync::atomic::Ordering::Relaxed);
            IN_TRAY.store(to_tray, std::sync::atomic::Ordering::Relaxed);
            if to_tray {
                tracing::info!("main window closed to the tray");
            }
            true
        });
        shell.update(cx, |_, cx| window_place::follow(window_place::Which::Main, window, cx));
    });
}

/// The tray icon and the loop that answers its menu.
fn start_tray(shell: &gpui::Entity<Shell>, cx: &mut App) {
    let Some(tray) = tray::Tray::new() else {
        return;
    };
    TRAY_UP.store(true, std::sync::atomic::Ordering::Relaxed);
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

/// A start that can not go on. On windows there is no console, so a box: else the app
/// just did not come and nobody knew why.
fn start_failed(msg: &str) {
    eprintln!("kopermail: {msg}");
    #[cfg(windows)]
    {
        use windows_sys::Win32::UI::WindowsAndMessaging::{MB_ICONERROR, MB_OK, MessageBoxW};
        let wide = |s: &str| s.encode_utf16().chain(Some(0)).collect::<Vec<u16>>();
        let (text, title) = (wide(msg), wide(::settings::DISPLAY_NAME));
        // SAFETY: both are 0-ended utf-16 buffers that live till the call returns, and a
        // null owner window is allowed
        unsafe {
            MessageBoxW(std::ptr::null_mut(), text.as_ptr(), title.as_ptr(), MB_OK | MB_ICONERROR);
        }
    }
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
            watch_main_window(shell, cx);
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
    // the helper of Dictate: microphone and speech model, no window
    if std::env::args_os().nth(1).is_some_and(|a| a == dictate::WORKER_ARG) {
        std::process::exit(dictate::run_worker(std::env::args_os()));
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
    // half moved data folder: no start, a new empty cache would hide the mail. The demo
    // touches the real folders not at all
    if !demo && let Err(e) = ::settings::migrate_old_dirs() {
        start_failed(&e);
        anyhow::bail!(e);
    }
    if !demo {
        open_files::clean();
    }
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
        // --demo-lang=nl: an other language than english
        s.general.language = Some(
            std::env::args().find_map(|a| a.strip_prefix("--demo-lang=").map(str::to_owned)).unwrap_or_else(|| "en".into()),
        );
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
    // before anything makes a text
    lang::set(settings.general.language.as_deref());
    // the date picker and the text fields have there own texts
    gpui_kit::component::set_locale(lang::library_code());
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
    if !demo && let Ok(data) = ::settings::data_dir() {
        mail_import::wipe_tmp_at_start(&data);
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
        // a mail with odd html, that is caught. Not the message, it can have text of the mail
        if mail::format::is_drawing() {
            tracing::warn!("the html library crashed at {:?}", info.location());
            return;
        }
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
    if !demo {
        accounts::remove_first::finish_removal(
            &paths.database,
            &paths.profile,
            &paths.settings,
            &mut settings,
        );
    }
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
            if !demo {
                match ::settings::data_dir() {
                    Ok(dir) => window_place::load(&dir),
                    Err(e) => tracing::warn!("no data folder for the window size: {e}"),
                }
            }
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
                // a first sign-in that failed left a profile too: that asks which account
                let s = shell.read(cx);
                if s.paths.profile.exists() && !s.hidden_account(&s.active_id) {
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
            watch_main_window(&shell, cx);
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
            // the rule below decides. By itself gpui quits at the last window too, so a close
            // to the tray was the end of the app
            cx.set_quit_mode(gpui::QuitMode::Explicit);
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
