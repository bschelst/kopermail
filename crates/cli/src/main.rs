// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Sign in like the app does and print which endpoints Outlook web calls.
//! Ids are redacted and tokens are never printed. Stop with Ctrl-C.
//!
//! --show     visible browser
//! -v         log hosts the page talks to (hosts only)
//! --sync     after sign-in, sync folders and messages into the app cache, print counts only

use std::collections::BTreeSet;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::{Context, Result};
use mail::{SyncLimits, SyncReport};
use outlook_core::SessionState;
use session::{SessionConfig, SessionEvent, SessionHandle, TokenCache};
use store::Store;

/// the web app needs a moment after sign-in before it called every api once
const SETTLE: Duration = Duration::from_secs(8);
const SYNC_ATTEMPTS: u32 = 3;

async fn sync_with_retry(handle: SessionHandle, store: Arc<Mutex<Store>>) -> Result<SyncReport> {
    let mut last = None;
    for attempt in 1..=SYNC_ATTEMPTS {
        tokio::time::sleep(SETTLE).await;
        match mail::sync(&handle, &store, SyncLimits::default()).await {
            Ok(r) => return Ok(r),
            Err(e) => {
                eprintln!("-- sync attempt {attempt} failed: {e:#}");
                last = Some(e);
            }
        }
    }
    Err(last.unwrap_or_else(|| anyhow::anyhow!("sync did not run")))
}

/// The cache key comes from the keyring, which blocks, so get it before the runtime starts.
fn main() -> Result<()> {
    settings::migrate_old_dirs().map_err(anyhow::Error::msg)?;
    let dirs = settings::project_dirs()?;
    // --folders: show how the cached folder tree hangs together, then stop
    if std::env::args().any(|a| a == "--folders") {
        let (key, _) = vault::cache_key(&dirs.config_dir().join("cache.key"))
            .context("cannot get the cache key")?;
        let (store, _) = Store::open_encrypted(&settings::data_dir()?.join("mail.db"), key.hex())
            .context("cannot open the encrypted mail cache")?;
        let folders = store.folders()?;
        let known: std::collections::HashSet<&str> =
            folders.iter().map(|f| f.id.as_str()).collect();
        let roots = folders.iter().filter(|f| f.parent_id.is_none()).count();
        let orphans: Vec<_> = folders
            .iter()
            .filter(|f| f.parent_id.as_deref().is_some_and(|p| !known.contains(p)))
            .collect();
        println!(
            "folders {}, top level {roots}, parent not cached {}",
            folders.len(),
            orphans.len()
        );
        for f in folders.iter().filter(|f| f.parent_id.is_none()) {
            println!("  top: {}", f.name.escape_debug());
        }
        for f in orphans.iter().take(20) {
            println!("  orphan: {}", f.name.escape_debug());
        }
        return Ok(());
    }
    let store = if std::env::args().any(|a| a == "--sync") {
        std::fs::create_dir_all(settings::data_dir()?)?;
        let (key, _) = vault::cache_key(&dirs.config_dir().join("cache.key"))
            .context("cannot get the cache key")?;
        let (store, _) = Store::open_encrypted(&settings::data_dir()?.join("mail.db"), key.hex())
            .context("cannot open the encrypted mail cache")?;
        Some(Arc::new(Mutex::new(store)))
    } else {
        None
    };
    tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?
        .block_on(probe(store))
}

async fn probe(store: Option<Arc<Mutex<Store>>>) -> Result<()> {
    let has = |flag: &str| std::env::args().any(|a| a == flag);
    let filter = if has("-v") || has("--verbose") {
        "warn,session=debug,mail=info"
    } else {
        "warn,session=info,mail=info"
    };
    // logs on stderr, so `> probe.txt` only gets the endpoint list
    tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_writer(std::io::stderr)
        .init();
    let settings = settings::load(&settings::default_path()?);
    let cfg = SessionConfig {
        start_url: None,
        browser: settings.general.browser,
        profile_dir: settings::data_dir()?.join("browser-profile"),
        headless: settings.general.headless && !has("--show"),
        account_hint: settings.general.account.clone(),
        account_name: None,
        sign_in_window: false,
        label: "cli".into(),
        gateway: None,
    };
    // taken once on the first Ready, so the sync runs exactly once
    let mut pending_sync = store;

    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    let (handle, commands) = session::handle();
    let task = tokio::spawn(session::run(cfg, TokenCache::default(), tx, commands));
    let mut sync_task: Option<tokio::task::JoinHandle<Result<SyncReport>>> = None;

    let mut seen = BTreeSet::new();
    loop {
        tokio::select! {
            _ = tokio::signal::ctrl_c() => break,
            done = async { sync_task.as_mut().unwrap().await }, if sync_task.is_some() => {
                sync_task = None;
                match done {
                    Ok(Ok(r)) => eprintln!(
                        "-- sync done: {} folders, {} messages, {} folders failed{}",
                        r.folders, r.messages, r.failed_folders,
                        r.first_error.map(|e| format!(" (first error: {e})")).unwrap_or_default()
                    ),
                    Ok(Err(e)) => eprintln!("-- sync failed: {e:#}"),
                    Err(e) => eprintln!("-- sync task crashed: {e}"),
                }
            }
            ev = rx.recv() => match ev {
                Some(SessionEvent::Endpoint(ep)) => {
                    if seen.insert(ep.clone()) {
                        println!("{:6} {}{}", ep.method, ep.host, ep.path);
                    }
                }
                Some(SessionEvent::State(SessionState::Failed(e))) => anyhow::bail!("session failed: {e}"),
                Some(SessionEvent::State(s)) => {
                    let ready = matches!(s, SessionState::Ready { .. });
                    eprintln!("-- {s:?}");
                    if ready && let Some(store) = pending_sync.take() {
                        eprintln!("-- syncing in {} s", SETTLE.as_secs());
                        sync_task = Some(tokio::spawn(sync_with_retry(handle.clone(), store)));
                    }
                }
                Some(SessionEvent::WindowStays { minimized }) => {
                    eprintln!("-- the sign-in window stays open (minimized: {minimized})");
                }
                None => break,
            },
        }
    }
    drop(rx);
    task.abort();
    eprintln!("-- {} distinct endpoints", seen.len());
    Ok(())
}
