// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! OneDrive in the app, like OneDrive on the web: home (cards and the recent files),
//! my files with its folders, shared with you. The state, the loading and the
//! downloads; how it looks is in drive_view.rs. Through microsoft graph. The "browse
//! by" lists and the followed sites are in drive_browse.rs.

use lang::{tk, tr};
use gpui::{AppContext as _, Context, Entity, Subscription, Window};
use gpui_kit::component::input::{InputEvent, InputState};
use mail::onedrive::DriveFile;

use crate::account_pick::Page;
use crate::state::Shell;

/// when the own OneDrive address is not known (yet): the onedrive site sends you on
pub(crate) const ONEDRIVE_WEB: &str = "https://onedrive.live.com/";
pub(crate) const KINDS: [&str; 6] = [tk!("All"), "Word", "Excel", "PowerPoint", "PDF", tk!("Other")];

/// The part of OneDrive on screen, the items on the left.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DriveSection {
    #[default]
    Home,
    Mine,
    Shared,
    /// shared with you, by the person
    People,
    /// the recordings of your meetings
    Meetings,
    /// photos and videos
    Media,
    /// a followed site of quick access, by its place in the list
    Site(usize),
}

impl DriveSection {
    /// it shows a folder tree (my files or the library of a site)
    pub(crate) fn has_folders(self) -> bool {
        matches!(self, DriveSection::Mine | DriveSection::Site(_))
    }
}

#[derive(Default)]
pub struct DriveState {
    pub files: Vec<DriveFile>,
    pub loaded: bool,
    pub loading: bool,
    pub error: Option<String>,
    /// "All" or a kind of file
    pub kind: &'static str,
    /// the account picked in the header, None: the open one
    pub account: Option<String>,
    /// the account the files are of, to load again after a switch
    pub shown: Option<String>,
    /// files being fetched right now (by file_key), the row says so
    pub fetching: std::collections::HashSet<String>,
    /// the web address of the shown OneDrive, for "Create or upload" and open in browser
    pub web_url: Option<String>,
    /// files downloaded in this run and where they went, the row shows a check
    pub saved: std::collections::HashMap<String, std::path::PathBuf>,
    pub section: DriveSection,
    /// my files: what is in the open folder
    pub mine: Vec<DriveFile>,
    pub mine_loading: bool,
    /// the account and folder `mine` is of, None: not asked yet
    pub mine_of: Option<(String, String)>,
    /// the folders opened from the top, the last one is shown
    pub path: Vec<DriveFile>,
    /// the filter box: by name or by person
    pub query: Option<Entity<InputState>>,
    pub query_sub: Option<Subscription>,
    /// an outlook.com account: no search api, so no people, media or sites
    pub personal: bool,
    pub browse: crate::drive_browse::Browse,
}

impl DriveState {
    /// The filter text, lower case; empty: no filter.
    pub(crate) fn query_text(&self, cx: &gpui::App) -> String {
        self.query
            .as_ref()
            .map(|q| q.read(cx).value().trim().to_lowercase())
            .unwrap_or_default()
    }
}

/// A file passes the filter on its name, who changed it, its owner or where it is.
pub(crate) fn matches_query(f: &DriveFile, q: &str) -> bool {
    q.is_empty()
        || [&f.name, &f.by, &f.owner, &f.location]
            .iter()
            .any(|s| s.to_lowercase().contains(q))
}

/// What identifies a file in the rows: its id, else its name (a test file has no id).
pub(crate) fn file_key(f: &DriveFile) -> String {
    if f.item_id.is_empty() {
        f.name.clone()
    } else {
        format!("{}/{}", f.drive_id, f.item_id)
    }
}

/// the column with the buttons, wide enough for "Downloading..." and "Saved"
pub(crate) const ACTIONS_W: f32 = 190.;

impl Shell {
    pub fn open_drive(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.view = crate::state::View::Drive;
        if self.drive.query.is_none() {
            let q =
                cx.new(|cx| InputState::new(window, cx).placeholder(tr!("Filter by name or person")));
            self.drive.query_sub = Some(cx.subscribe(&q, |_, _, _: &InputEvent, cx| cx.notify()));
            self.drive.query = Some(q);
        }
        let want = self.shown_account(Page::Drive, self.drive.account.as_deref());
        // other account than the files are of (picked, or the open one changed)
        if (!self.drive.loaded || self.drive.shown != want) && !self.drive.loading {
            self.load_drive(cx);
        }
        cx.notify();
    }

    pub(crate) fn load_drive(&mut self, cx: &mut Context<Self>) {
        let Some(acct) = self.shown_account(Page::Drive, self.drive.account.as_deref()) else {
            self.drive.error = Some(Page::Drive.needs().into());
            return;
        };
        let Some(h) = self.handle_for(&acct) else {
            self.drive.error = Some(tr!(
                "Sign in to {acct} to see its files", acct = self.account_name(&acct)));
            return;
        };
        // another account: my files of that one, from the top
        if self.drive.shown.as_deref() != Some(acct.as_str()) {
            self.drive.mine.clear();
            self.drive.mine_of = None;
            self.drive.path.clear();
        }
        self.drive.personal = matches!(self.kind_of(&acct), settings::AccountKind::Personal);
        self.drive.shown = Some(acct);
        // load again is everything again: the browse lists and the sites too
        self.drive.browse = Default::default();
        self.drive.mine_of = None;
        if !self.drive.personal {
            self.load_sites(cx);
        }
        self.load_section(cx);
        self.drive.files.clear();
        self.drive.loading = true;
        self.drive.error = None;
        let personal = self.drive.personal;
        let task = self.rt.spawn(async move {
            // the address may fail on its own, the files still show
            let web = mail::onedrive::web_url(&h).await.ok().flatten();
            if personal {
                let files = mail::onedrive::recent(&h)
                    .await
                    .map_err(mail::onedrive::personal_refused)?;
                return anyhow::Ok((files, web, None));
            }
            let me = mail::onedrive::search::my_address(&h).await.ok();
            let found = mail::onedrive::search::recent(
                &h,
                web.as_deref().unwrap_or_default(),
                me.as_deref().unwrap_or_default(),
            )
            .await;
            // search first, the old list (gone after november 2026) when that fails
            let files = match found {
                Ok(l) if !l.is_empty() => l,
                Ok(_) => mail::onedrive::recent(&h).await.unwrap_or_default(),
                Err(e) => {
                    tracing::warn!("onedrive search: {e:#}");
                    mail::onedrive::recent(&h).await.map_err(|_| e)?
                }
            };
            anyhow::Ok((files, web, me))
        });
        cx.spawn(async move |this, cx| {
            let out = task.await;
            let _ = this.update(cx, |s, cx| {
                s.drive.loading = false;
                match out {
                    Ok(Ok((files, web, me))) => {
                        s.drive.files = files;
                        s.drive.web_url = web;
                        s.drive.browse.me = me;
                        s.drive.loaded = true;
                    }
                    Ok(Err(e)) => {
                        tracing::warn!("onedrive: {e:#}");
                        s.drive.error = Some(s.drive_error_text(&e));
                    }
                    Err(e) => s.drive.error = Some(format!("{e}")),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// A file of OneDrive here: downloaded (save) or opened with its program. Too big,
    /// or a file that can run code: the browser instead.
    pub(crate) fn drive_fetch(&mut self, f: DriveFile, save: bool, cx: &mut Context<Self>) {
        let risky = mail::attachments::risky_reason(&f.name);
        if f.size > mail::onedrive::MAX_OPEN_BYTES || (!save && risky.is_some()) {
            // say why, a risky one only is shown in onedrive, not run
            self.notice = Some(match risky.filter(|_| !save) {
                Some(why) => tr!("{name} opens in the browser: {why}", name = f.name, why = why),
                None => tr!("{name} opens in the browser", name = f.name),
            });
            let url = f.url.clone();
            self.open_link(&url, cx);
            return;
        }
        let Some(h) = self
            .shown_account(Page::Drive, self.drive.account.as_deref())
            .and_then(|a| self.handle_for(&a))
        else {
            self.notice = Some(tr!("Sign in to that account first").into());
            return;
        };
        let dir = if save {
            self.download_dir()
        } else {
            match settings::project_dirs() {
                Ok(d) => d.cache_dir().join("onedrive"),
                Err(e) => {
                    self.notice = Some(tr!("Cannot open: {e}", e = e));
                    return;
                }
            }
        };
        let key = file_key(&f);
        // a second click while it runs does nothing
        if !self.drive.fetching.insert(key.clone()) {
            return;
        }
        self.notice = Some(tr!("Fetching {name}...", name = f.name));
        cx.notify();
        let task = self.rt.spawn(async move {
            let bytes = mail::onedrive::download(&h, &f).await?;
            tokio::task::spawn_blocking(move || mail::attachments::save_to(&dir, &f.name, &bytes))
                .await?
        });
        cx.spawn(async move |this, cx| {
            let out = task.await;
            let _ = this.update(cx, |s, cx| {
                s.drive.fetching.remove(&key);
                match out {
                    Ok(Ok(path)) if save => {
                        s.notice = Some(tr!("Saved to {path}", path = path.display()));
                        s.drive.saved.insert(key, path);
                    }
                    Ok(Ok(path)) => {
                        s.notice = None;
                        cx.open_with_system(&path);
                    }
                    Ok(Err(e)) => s.notice = Some(tr!("Could not fetch the file: {e}", e = format!("{:#}", e))),
                    Err(e) => s.notice = Some(tr!("Could not fetch the file: {e}", e = e)),
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(crate) fn set_drive_section(&mut self, section: DriveSection, cx: &mut Context<Self>) {
        // another folder tree (my files or a site): from its top
        if section.has_folders() && section != self.drive.section {
            self.drive.path.clear();
        }
        if section == DriveSection::People {
            self.drive.browse.person = None;
        }
        self.drive.section = section;
        self.load_section(cx);
        cx.notify();
    }

    /// Open a folder of my files (one level deeper).
    pub(crate) fn open_drive_folder(&mut self, f: DriveFile, cx: &mut Context<Self>) {
        self.drive.path.push(f);
        self.load_mine(cx);
    }

    /// Back to a folder of the path: 0 is the top.
    pub(crate) fn drive_crumb(&mut self, depth: usize, cx: &mut Context<Self>) {
        self.drive.path.truncate(depth);
        self.load_mine(cx);
    }

    /// What is in the open folder of my files, unless that is on screen already.
    pub(crate) fn load_mine(&mut self, cx: &mut Context<Self>) {
        let Some(acct) = self.shown_account(Page::Drive, self.drive.account.as_deref()) else {
            return;
        };
        let Some(h) = self.handle_for(&acct) else {
            return;
        };
        let folder = self.drive.path.last().cloned();
        // the top of a site is its library, deeper folders go by their drive like mine
        let site = match self.drive.section {
            DriveSection::Site(i) => match self.drive.browse.sites.get(i) {
                Some(site) => Some(site.clone()),
                None => return,
            },
            _ => None,
        };
        let root = site.as_ref().map(|s| s.id.clone()).unwrap_or_default();
        let key = (
            acct,
            format!(
                "{root}|{}",
                folder.as_ref().map(file_key).unwrap_or_default()
            ),
        );
        if self.drive.mine_of.as_ref() == Some(&key) && !self.drive.mine.is_empty() {
            cx.notify();
            return;
        }
        self.drive.mine.clear();
        self.drive.mine_loading = true;
        self.drive.mine_of = Some(key.clone());
        let personal = self.drive.personal;
        let task = self.rt.spawn(async move {
            match (&site, &folder) {
                (Some(site), None) => mail::onedrive::search::site_root(&h, site).await,
                _ if personal => mail::onedrive::children(&h, folder.as_ref())
                    .await
                    .map_err(mail::onedrive::personal_refused),
                _ => mail::onedrive::children(&h, folder.as_ref()).await,
            }
        });
        cx.spawn(async move |this, cx| {
            let out = task.await;
            let _ = this.update(cx, |s, cx| {
                // another folder was opened in the mean time: this answer is old
                if s.drive.mine_of.as_ref() != Some(&key) {
                    return;
                }
                s.drive.mine_loading = false;
                match out {
                    Ok(Ok(list)) => s.drive.mine = list,
                    Ok(Err(e)) => {
                        tracing::warn!("onedrive folder: {e:#}");
                        s.drive.mine_of = None;
                        s.notice = Some(tr!("Folder not loaded: {e}", e = s.drive_error_text(&e)));
                    }
                    Err(e) => s.notice = Some(tr!("Folder not loaded: {e}", e = e)),
                }
                cx.notify();
            });
        })
        .detach();
    }
}

impl Shell {
    /// The text for a onedrive call that failed, for the account that is shown.
    pub(crate) fn drive_error_text(&self, e: &anyhow::Error) -> String {
        let acct = self.drive.shown.as_deref().unwrap_or(&self.active_id);
        error_text(&format!("{e:#}"), self.gateway_name(acct).as_deref())
    }
}

/// Plain words when the session has no graph token. On a phone gateway that stays
/// so: it gets the mobile outlook page and that one never asks for a graph token.
fn error_text(raw: &str, gateway: Option<&str>) -> String {
    if !raw.contains("no graph token") {
        return raw.chars().take(200).collect();
    }
    match gateway {
        Some(name) => {
            let on = if name.is_empty() { tr!("a gateway").into() } else { tr!("the gateway {name}", name = name) };
            tr!(
                "This account runs on {on}, and Outlook gave no access to OneDrive there. \
                 On a phone it never does. Mail and calendar are not affected.", on = on)
        }
        None => tr!("Outlook gave no access to OneDrive yet. Try Refresh in a minute.").into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_graph_token_is_told_in_plain_words() {
        let raw = "no graph token in this session, outlook did not finish loading";
        assert!(error_text(raw, Some("Phone")).contains("the gateway Phone"));
        assert!(error_text(raw, Some("")).contains("runs on a gateway,"));
        assert!(error_text(raw, None).contains("Try Refresh"));
        assert_eq!(error_text("http 403", Some("Phone")), "http 403");
        assert_eq!(error_text(&"é".repeat(300), None).chars().count(), 200);
    }

    #[test]
    fn filter_looks_at_name_people_and_place() {
        let f = DriveFile {
            name: "Plan.docx".into(),
            by: "Ann Smith".into(),
            owner: "Walter".into(),
            location: "WorkersCouncil_BE".into(),
            ..Default::default()
        };
        assert!(matches_query(&f, ""));
        assert!(matches_query(&f, "plan"));
        assert!(matches_query(&f, "smith"));
        assert!(matches_query(&f, "walter"));
        assert!(matches_query(&f, "council"));
        assert!(!matches_query(&f, "excel"));
    }
}
