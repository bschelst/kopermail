// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Get a spelling dictionary from within the app: the hunspell files of libreoffice,
//! from its public dictionaries repository, into the own folder of the app. No root,
//! no package manager, works the same on windows.

use lang::tr;
use gpui::Context;

use crate::state::Shell;

use crate::spell_offers::{Offer, offer_for};

/// One file, at most `MAX_DIC_BYTES`, read in pieces so a wrong answer can not fill
/// the memory.
async fn fetch(client: &reqwest::Client, url: &str) -> Result<Vec<u8>, String> {
    let mut resp = client.get(url).send().await.map_err(|e| e.to_string())?;
    if !resp.status().is_success() {
        return Err(tr!("the server said {status}", status = resp.status()));
    }
    let max = crate::spell::MAX_DIC_BYTES as usize;
    let mut out = Vec::new();
    while let Some(chunk) = resp.chunk().await.map_err(|e| e.to_string())? {
        if out.len() + chunk.len() > max {
            return Err(tr!("the file is too big for a dictionary").into());
        }
        out.extend_from_slice(&chunk);
    }
    if out.is_empty() {
        return Err(tr!("the file came back empty").into());
    }
    Ok(out)
}

/// Both files, then into the folder: first under a temporary name, so a broken
/// download never leaves half a dictionary that looks complete.
async fn download(offer: &'static Offer, dir: std::path::PathBuf) -> Result<(), String> {
    let client = netproxy::apply(reqwest::Client::builder())
        .timeout(std::time::Duration::from_secs(120))
        .https_only(true)
        .build()
        .map_err(|e| e.to_string())?;
    let aff = fetch(&client, &offer.url("aff")).await?;
    let dic = fetch(&client, &offer.url("dic")).await?;
    // it must load, else it is not kept
    let check = spellbook::Dictionary::new(
        &String::from_utf8_lossy(&aff),
        &String::from_utf8_lossy(&dic),
    );
    if let Err(e) = check {
        return Err(tr!("the dictionary does not load: {e}", e = e));
    }
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    for (ext, bytes) in [("aff", &aff), ("dic", &dic)] {
        let done = dir.join(format!("{}.{ext}", offer.code));
        let part = dir.join(format!("{}.{ext}.part", offer.code));
        std::fs::write(&part, bytes).map_err(|e| e.to_string())?;
        std::fs::rename(&part, &done).map_err(|e| e.to_string())?;
    }
    Ok(())
}

impl Shell {
    /// "Get" next to a language in the settings: download it and check with it at once.
    pub(crate) fn get_dictionary(&mut self, code: &str, cx: &mut Context<Self>) {
        let (Some(offer), Some(dir)) = (offer_for(code), crate::spell::own_dir()) else {
            return;
        };
        if self.dict_busy.is_some() {
            return;
        }
        // the demo fetches nothing from the internet
        if self.demo {
            self.notice = Some(tr!("Demo mode: dictionaries are not downloaded").into());
            cx.notify();
            return;
        }
        self.dict_busy = Some(code.to_owned());
        self.notice = Some(tr!("Getting the {name} dictionary...", name = offer.shown()));
        let job = self.rt.spawn(download(offer, dir));
        cx.spawn(async move |this, cx| {
            let out = job.await.map_err(|e| e.to_string()).and_then(|r| r);
            let _ = this.update(cx, |s, cx| {
                s.dict_busy = None;
                match out {
                    Ok(()) => {
                        tracing::info!("spelling: dictionary {} downloaded", offer.code);
                        s.notice = Some(tr!("{name} dictionary added", name = offer.shown()));
                        let m = &s.settings.mail;
                        crate::spell::reload(
                            crate::spell::wanted(&m.spell_languages),
                            m.own_words.clone(),
                        );
                    }
                    Err(e) => {
                        tracing::warn!("spelling: dictionary {} not downloaded: {e}", offer.code);
                        s.notice = Some(tr!(
                            "The {name} dictionary could not be got: {e}", name = offer.shown(), e = e));
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
}
