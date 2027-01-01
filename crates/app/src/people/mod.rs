// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! People: the contacts of the account in the app, like outlook web. Search, details,
//! new / edit / delete, export as vCard or CSV and import vCards.

mod card;
pub(crate) mod demo;
pub(crate) mod layout;
pub(crate) mod table;
pub(crate) mod view;

use lang::{tr, trn};
use gpui::{AppContext as _, Context, Entity, Window};
use gpui_kit::component::input::InputState;
use mail::contacts::{Contact, NewContact, Phone, PhoneKind};

use crate::account_pick::Page;
use crate::state::Shell;

#[derive(Default)]
pub struct PeopleState {
    pub list: Vec<Contact>,
    pub loaded: bool,
    pub loading: bool,
    pub error: Option<String>,
    pub open: Option<String>,
    pub search: Option<Entity<InputState>>,
    pub form: Option<ContactForm>,
    /// redraws the list while typing in the search field
    pub search_sub: Option<gpui::Subscription>,
    /// what the left column picked: all, favorites, a category or a folder
    pub filter: PeopleFilter,
    /// the contact folders below the main one, and the contacts of the one picked
    pub folders: Vec<mail::contacts::ContactFolder>,
    pub folder_list: Vec<Contact>,
    /// the contacts with a tick, Delete works on those
    pub checked: std::collections::HashSet<String>,
    /// sorted on last name, else on first name (like outlook's Voornaam)
    pub by_last: bool,
    /// the contacts of the carddav address books, from the local copy
    pub dav: Vec<Contact>,
    /// the rows of the list, only the ones on screen are built
    pub rows: table::RowsState,
    /// the account picked in the tab line, None: the open one
    pub account: Option<String>,
    /// the account the list is of, a late answer of an other one is dropped
    pub shown: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum PeopleFilter {
    #[default]
    All,
    Favorites,
    Category(String),
    Folder(String),
}

pub struct ContactForm {
    /// None for a new contact
    pub id: Option<String>,
    pub name: Entity<InputState>,
    pub email: Entity<InputState>,
    pub phone: Entity<InputState>,
    pub mobile: Entity<InputState>,
    pub company: Entity<InputState>,
    pub title: Entity<InputState>,
    pub error: Option<String>,
}

/// Does the contact match the search text (name, address, company)?
pub fn matches(c: &Contact, q: &str) -> bool {
    let q = q.trim().to_lowercase();
    q.is_empty()
        || c.display_name.to_lowercase().contains(&q)
        || c.company.to_lowercase().contains(&q)
        || c.emails.iter().any(|e| e.to_lowercase().contains(&q))
}

/// The categories the contacts have, sorted, each once.
pub fn categories_of(list: &[Contact]) -> Vec<String> {
    let mut out: Vec<String> = list
        .iter()
        .flat_map(|c| c.categories.iter().cloned())
        .collect();
    out.sort_by_key(|c| c.to_lowercase());
    out.dedup();
    out.truncate(50);
    out
}

/// First name order, like the "Voornaam" sort of outlook.
pub fn sorted(mut list: Vec<Contact>) -> Vec<Contact> {
    list.sort_by_key(|c| c.display_name.to_lowercase());
    list
}

/// Contacts being dragged onto a contact folder: the ticked ones, or the one under
/// the mouse.
#[derive(Clone)]
pub struct DraggedContacts {
    pub ids: Vec<String>,
    pub label: String,
}

/// A folder that is loaded from the server when it is picked.
fn on_server(f: &PeopleFilter) -> bool {
    matches!(f, PeopleFilter::Folder(id) if !crate::caldav::is_dav(id))
}

/// A change to a contact folder, done on the server.
enum FolderOp {
    Create(String),
    Rename(String, String),
    Delete(String),
}

impl Shell {
    /// The contacts the list shows now: of the picked folder, or the main list cut
    /// down to favorites or a category.
    pub fn people_shown(&self) -> Vec<&Contact> {
        let favs = &self.settings.general.people_favorites;
        match &self.people.filter {
            PeopleFilter::All => self.people.list.iter().chain(self.people.dav.iter()).collect(),
            PeopleFilter::Favorites => self
                .people
                .list
                .iter()
                .filter(|c| favs.contains(&c.id))
                .collect(),
            PeopleFilter::Category(cat) => self
                .people
                .list
                .iter()
                .filter(|c| c.categories.contains(cat))
                .collect(),
            PeopleFilter::Folder(id) if crate::caldav::is_dav(id) => {
                self.people.dav.iter().filter(|c| &c.folder_id == id).collect()
            }
            PeopleFilter::Folder(_) => self.people.folder_list.iter().collect(),
        }
    }

    /// Pick what the list shows; a folder loads its contacts from the server.
    pub fn people_pick(&mut self, f: PeopleFilter, cx: &mut Context<Self>) {
        if let PeopleFilter::Folder(id) = &f
            && !crate::caldav::is_dav(id)
        {
            let id = id.clone();
            let (asked, shown) = (f.clone(), self.people.shown.clone());
            self.people.folder_list.clear();
            self.people.loading = true;
            self.people_server(
                tr!("Loading the contact folder"),
                move |h| async move { mail::contacts::contacts(&h, Some(&id)).await },
                move |shell, list, _| {
                    // an other account, or an other folder that has its own answer to come
                    let p = &mut shell.people;
                    if p.shown != shown || (p.filter != asked && on_server(&p.filter)) {
                        return;
                    }
                    p.loading = false;
                    if p.filter == asked {
                        p.folder_list = sorted(list);
                    }
                },
                cx,
            );
        }
        self.people.filter = f;
        self.people.open = None;
        cx.notify();
    }

    /// The folders under Contacts, for the left column. A failure only hides them.
    fn load_contact_folders(&mut self, cx: &mut Context<Self>) {
        let Some((acct, h)) = self.people_handle() else {
            return;
        };
        let task = self
            .rt
            .spawn(async move { mail::contacts::contact_folders(&h).await });
        cx.spawn(async move |this, cx| match task.await {
            Ok(Ok(list)) => {
                let _ = this.update(cx, |s, cx| {
                    // picked an other account while this one was loading
                    if s.people.shown.as_deref() != Some(acct.as_str()) {
                        return;
                    }
                    s.people.folders = list;
                    cx.notify();
                });
            }
            Ok(Err(e)) => tracing::warn!("contact folders: {e:#}"),
            Err(e) => tracing::warn!("contact folders task: {e}"),
        })
        .detach();
    }

    /// Asks a name, then makes a contact folder with it.
    pub(crate) fn new_contact_folder(&mut self, window: &mut gpui::Window, cx: &mut Context<Self>) {
        if self.needs_account(tr!("New contact folder"), cx) {
            return;
        }
        self.ask_text(
            tr!("New contact folder"),
            tr!("The folder comes under Contacts, also in Outlook."),
            tr!("Name of the folder"),
            tr!("Create"),
            |s, name, cx| s.contact_folder_op(FolderOp::Create(name), cx),
            window,
            cx,
        );
    }

    pub(crate) fn rename_contact_folder(
        &mut self,
        id: String,
        now: String,
        window: &mut gpui::Window,
        cx: &mut Context<Self>,
    ) {
        self.ask_text(
            tr!("Rename {now}", now = now),
            tr!("The new name of the contact folder."),
            &now,
            tr!("Rename"),
            move |s, name, cx| s.contact_folder_op(FolderOp::Rename(id, name), cx),
            window,
            cx,
        );
    }

    pub(crate) fn ask_delete_contact_folder(&mut self, id: String, name: String, cx: &mut Context<Self>) {
        self.ask(
            tr!("Delete {name}?", name = name),
            tr!("The folder and the contacts in it are deleted, also in Outlook."),
            tr!("Delete"),
            true,
            move |s, cx| s.contact_folder_op(FolderOp::Delete(id), cx),
            cx,
        );
    }

    /// Runs a folder change on the server, then reads the folders again.
    fn contact_folder_op(&mut self, op: FolderOp, cx: &mut Context<Self>) {
        let Some((_, h)) = self.people_handle() else {
            self.notice = Some(tr!("Sign in first to change contact folders").into());
            return;
        };
        let done = match &op {
            FolderOp::Create(_) => tr!("Contact folder made"),
            FolderOp::Rename(..) => tr!("Contact folder renamed"),
            FolderOp::Delete(_) => tr!("Contact folder deleted"),
        };
        // a deleted folder that was open: back to all contacts
        if let FolderOp::Delete(id) = &op
            && self.people.filter == PeopleFilter::Folder(id.clone())
        {
            self.people.filter = PeopleFilter::All;
        }
        let task = self.rt.spawn(async move {
            match op {
                FolderOp::Create(name) => mail::contacts::create_contact_folder(&h, &name)
                    .await
                    .map(|_| ()),
                FolderOp::Rename(id, name) => {
                    mail::contacts::rename_contact_folder(&h, &id, &name).await
                }
                FolderOp::Delete(id) => mail::contacts::delete_contact_folder(&h, &id).await,
            }
        });
        cx.spawn(async move |this, cx| {
            let res = task.await;
            let _ = this.update(cx, |s, cx| {
                s.notice = Some(match res {
                    Ok(Ok(())) => done.to_owned(),
                    Ok(Err(e)) => format!("{e:#}"),
                    Err(e) => tr!("Contact folder change failed: {e}", e = e),
                });
                s.load_contact_folders(cx);
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// The contacts a drag takes: all ticked ones when this one is ticked too.
    pub(crate) fn dragged_contacts(&self, id: &str, name: &str) -> DraggedContacts {
        let checked = &self.people.checked;
        if checked.contains(id) && checked.len() > 1 {
            DraggedContacts {
                ids: checked.iter().cloned().collect(),
                label: trn!(checked.len(), "{n} contact", "{n} contacts"),
            }
        } else {
            DraggedContacts {
                ids: vec![id.to_owned()],
                label: name.to_owned(),
            }
        }
    }

    /// Moves contacts to a folder, None: back to the default Contacts. A contact is in
    /// one folder only, so this is a move, the contact itself stays.
    pub(crate) fn move_contacts(
        &mut self,
        ids: Vec<String>,
        target: Option<String>,
        cx: &mut Context<Self>,
    ) {
        // already there: nothing to do
        let here = match &self.people.filter {
            PeopleFilter::Folder(f) => Some(f.clone()),
            _ => None,
        };
        if ids.is_empty() || here == target {
            return;
        }
        let what = if ids.len() == 1 {
            tr!("Moving the contact").to_owned()
        } else {
            trn!(ids.len(), "Moving {n} contact", "Moving {n} contacts")
        };
        self.notice = Some(format!("{what}..."));
        let count = ids.len();
        self.people_server(
            tr!("Moving contacts"),
            move |h| async move {
                // one after the other: each is a copy and a delete
                // a failure halfway still reloads the lists: some did move
                let mut failed = 0usize;
                let mut no_photo = 0usize;
                let mut first: Option<String> = None;
                for id in &ids {
                    match mail::contacts::move_contact(&h, id, target.as_deref()).await {
                        Ok(m) if !m.photo_kept => no_photo += 1,
                        Ok(_) => {}
                        Err(e) => {
                            failed += 1;
                            first.get_or_insert_with(|| format!("{e:#}"));
                        }
                    }
                }
                Ok((failed, no_photo, first))
            },
            move |shell, (failed, no_photo, first): (usize, usize, Option<String>), cx| {
                let mut text = match first {
                    Some(e) if failed == count => tr!("Not moved: {e}", e = e),
                    Some(e) => tr!("{failed} of {count} not moved: {e}", failed = failed, count = count, e = e),
                    None if count == 1 => tr!("Contact moved").into(),
                    None => tr!("{count} contacts moved", count = count),
                };
                if no_photo > 0 {
                    text.push_str(&tr!(", {n} without its photo", n = no_photo));
                }
                shell.notice = Some(text);
                shell.after_contact_move(cx);
            },
            cx,
        );
    }

    /// Both lists again after a move: the main one and the open folder.
    fn after_contact_move(&mut self, cx: &mut Context<Self>) {
        self.people.checked.clear();
        self.people.open = None;
        self.load_people(cx);
        if let PeopleFilter::Folder(f) = self.people.filter.clone() {
            self.people_pick(PeopleFilter::Folder(f), cx);
        }
    }

    /// The star of a contact: on the Favorites list or off it.
    pub fn toggle_people_favorite(&mut self, id: String, cx: &mut Context<Self>) {
        self.update_settings(
            move |s| {
                let list = &mut s.general.people_favorites;
                match list.iter().position(|x| *x == id) {
                    Some(i) => {
                        list.remove(i);
                    }
                    None => list.push(id),
                }
            },
            cx,
        );
        cx.notify();
    }

    pub fn open_people(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.view = crate::state::View::People;
        if self.people.search.is_none() {
            let input = cx.new(|cx| InputState::new(window, cx).placeholder(tr!("Search contacts")));
            self.people.search_sub = Some(cx.subscribe(
                &input,
                |_, _, _: &gpui_kit::component::input::InputEvent, cx| cx.notify(),
            ));
            self.people.search = Some(input);
        }
        if !self.people.loaded {
            self.load_people(cx);
        }
        cx.notify();
    }

    /// The account picked in the tab line: its contacts from now on.
    pub(crate) fn people_switch(&mut self, id: String, cx: &mut Context<Self>) {
        self.people.account = Some(id);
        self.people.loaded = false;
        self.load_people(cx);
        cx.notify();
    }

    /// The account People shows and its session, None when that one is not signed in.
    pub(crate) fn people_handle(&self) -> Option<(String, session::SessionHandle)> {
        let acct = self.shown_account(Page::People, self.people.account.as_deref())?;
        let h = self.handle_for(&acct)?;
        Some((acct, h))
    }

    /// Like `server`, but trough the account People shows.
    fn people_server<T, Fut>(
        &mut self,
        what: &'static str,
        make: impl FnOnce(session::SessionHandle) -> Fut,
        then: impl FnOnce(&mut Self, T, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) where
        Fut: std::future::Future<Output = anyhow::Result<T>> + Send + 'static,
        T: Send + 'static,
    {
        if self.demo {
            return;
        }
        let Some((_, h)) = self.people_handle() else {
            self.notice = Some(tr!("{what}: sign in to that account first", what = what));
            return;
        };
        self.server_via(h, what, make, then, cx);
    }

    pub fn load_people(&mut self, cx: &mut Context<Self>) {
        self.dav_fill_people();
        let handle = self.people_handle();
        if handle.is_none() && self.demo {
            // made-up people, enough to check scroll, search and the letters with
            self.people.list = demo::contacts(300);
            self.people.loaded = true;
            self.people.error = None;
            return;
        }
        if handle.is_none()
            && self.settings.dav.iter().any(|a| a.collections.iter().any(|c| c.enabled && !c.is_calendar()))
        {
            // only carddav address books: those are all there is
            self.people.loaded = true;
            self.people.error = None;
            return;
        }
        if self.no_account() && self.settings.dav.is_empty() {
            self.people.error = Some(tr!("No account yet. Add one in Settings > Accounts to see your contacts").into());
            return;
        }
        // only imap or pop: there is nothing to sign in to, say where contacts can live
        if handle.is_none() && self.accounts_for(Page::People).is_empty() {
            self.people.loaded = true;
            self.people.error = Some(
                tr!("IMAP and POP accounts have no contacts on the server. In Settings > Calendar & contact accounts: \
                 add an address book on this computer, or a CardDAV account")
                    .into(),
            );
            return;
        }
        let Some((acct, _)) = handle else {
            self.people.error = Some(
                match self.shown_account(Page::People, self.people.account.as_deref()) {
                    Some(a) => tr!("Sign in to {a} to see its contacts", a = self.account_name(&a)),
                    None => tr!("Sign in to see your contacts").into(),
                },
            );
            return;
        };
        // an other account: nothing of the one before stays on screen
        if self.people.shown.as_deref() != Some(acct.as_str()) {
            self.people.list.clear();
            self.people.folders.clear();
            self.people.folder_list.clear();
            self.people.checked.clear();
            self.people.open = None;
            self.people.filter = PeopleFilter::All;
        }
        self.people.shown = Some(acct.clone());
        self.people.error = None;
        self.people.loading = true;
        self.people_server(
            tr!("Loading contacts"),
            |h| async move { mail::contacts::contacts(&h, None).await },
            move |shell, list, cx| {
                // picked an other account while this one was loading
                if shell.people.shown.as_deref() != Some(acct.as_str()) {
                    return;
                }
                shell.people.list = sorted(list);
                shell.people.loaded = true;
                shell.people.loading = false;
                shell.people.error = None;
                shell.load_contact_folders(cx);
                cx.notify();
            },
            cx,
        );
    }

    /// A new mail to this address.
    pub fn compose_to(&mut self, address: String, cx: &mut Context<Self>) {
        let draft = mail::Draft {
            to: vec![address],
            html: self.settings.mail.compose_html,
            ..mail::Draft::default()
        };
        self.open_compose_with(mail::ComposeKind::New, Some((draft, None)), cx);
    }

    pub fn edit_contact(
        &mut self,
        id: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.settings.dav.is_empty() && self.needs_account(tr!("New contact"), cx) {
            return;
        }
        let c = id
            .as_ref()
            .and_then(|id| {
                self.people
                    .list
                    .iter()
                    .chain(self.people.dav.iter())
                    .find(|c| &c.id == id)
            })
            .cloned()
            .unwrap_or_default();
        let phone_of = |k: PhoneKind| {
            c.phones
                .iter()
                .find(|p| p.kind == k)
                .map(|p| p.number.clone())
                .unwrap_or_default()
        };
        let mut field = |hint: &str, v: String| {
            let hint = hint.to_owned();
            cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder(hint)
                    .default_value(v)
            })
        };
        let form = ContactForm {
            id,
            name: field(tr!("Name"), c.display_name.clone()),
            email: field(
                tr!("Email address"),
                c.emails.first().cloned().unwrap_or_default(),
            ),
            phone: field(tr!("Work phone"), phone_of(PhoneKind::Business)),
            mobile: field(tr!("Mobile"), phone_of(PhoneKind::Mobile)),
            company: field(tr!("Company"), c.company.clone()),
            title: field(tr!("Job title"), c.job_title.clone()),
            error: None,
        };
        form.name.update(cx, |s, cx| s.focus(window, cx));
        self.people.form = Some(form);
        cx.notify();
    }

    pub fn save_contact(&mut self, cx: &mut Context<Self>) {
        let Some(f) = self.people.form.as_ref() else {
            return;
        };
        let read = |e: &Entity<InputState>| e.read(cx).value().trim().to_owned();
        let mut phones = Vec::new();
        for (kind, v) in [
            (PhoneKind::Business, read(&f.phone)),
            (PhoneKind::Mobile, read(&f.mobile)),
        ] {
            if !v.is_empty() {
                phones.push(Phone { kind, number: v });
            }
        }
        let email = read(&f.email);
        let new = NewContact {
            display_name: read(&f.name),
            emails: if email.is_empty() {
                Vec::new()
            } else {
                vec![email]
            },
            phones,
            company: read(&f.company),
            job_title: read(&f.title),
            ..NewContact::default()
        };
        let id = f.id.clone();
        // a carddav contact, or a new one in a carddav address book
        let book = if id.is_none() { self.dav_new_contact_book() } else { None };
        if id.as_deref().is_some_and(crate::caldav::is_dav) || book.is_some() {
            self.dav_save_contact(id, new, book, cx);
            return;
        }
        self.people_server(
            tr!("Saving the contact"),
            move |h| async move {
                match id {
                    Some(id) => mail::contacts::update_contact(&h, &id, &new).await,
                    None => mail::contacts::create_contact(&h, &new, None)
                        .await
                        .map(|_| ()),
                }
            },
            |shell, _, cx| {
                shell.people.form = None;
                shell.notice = Some(tr!("Contact saved").into());
                shell.load_people(cx);
            },
            cx,
        );
    }

    /// Delete the ticked contacts, one question for all of them.
    pub fn delete_checked(&mut self, cx: &mut Context<Self>) {
        let ids: Vec<String> = self.people.checked.iter().cloned().collect();
        if ids.is_empty() {
            return;
        }
        let n = ids.len();
        self.ask(
            trn!(n, "Delete {n} contact?", "Delete {n} contacts?"),
            tr!("They go to Deleted Items of your mailbox."),
            tr!("Delete"),
            true,
            move |s, cx| {
                s.people.open = None;
                s.people.checked.clear();
                let (dav, ids): (Vec<String>, Vec<String>) =
                    ids.into_iter().partition(|i| crate::caldav::is_dav(i));
                s.dav_delete_contacts(&dav, cx);
                if ids.is_empty() {
                    return;
                }
                s.people_server(
                    tr!("Deleting the contacts"),
                    move |h| async move {
                        for id in &ids {
                            mail::contacts::delete_contact(&h, id).await?;
                        }
                        Ok(())
                    },
                    |shell, _, cx| shell.load_people(cx),
                    cx,
                );
            },
            cx,
        );
    }

    pub fn delete_contact(&mut self, id: String, cx: &mut Context<Self>) {
        let name = self
            .people
            .list
            .iter()
            .chain(self.people.dav.iter())
            .find(|c| c.id == id)
            .map(|c| c.display_name.clone())
            .unwrap_or_default();
        if crate::caldav::is_dav(&id) {
            self.ask(
                tr!("Delete {name}?", name = name),
                tr!("It goes from the address book on the server."),
                tr!("Delete"),
                true,
                move |s, cx| {
                    s.people.open = None;
                    s.dav_delete_contacts(&[id], cx);
                },
                cx,
            );
            return;
        }
        self.ask(
            tr!("Delete {name}?", name = name),
            tr!("The contact goes to Deleted Items of your mailbox."),
            tr!("Delete"),
            true,
            move |s, cx| {
                s.people.open = None;
                s.people_server(
                    tr!("Deleting the contact"),
                    move |h| async move { mail::contacts::delete_contact(&h, &id).await },
                    |shell, _, cx| shell.load_people(cx),
                    cx,
                );
            },
            cx,
        );
    }

    /// Write the contacts to the download folder, as one .vcf or a .csv.
    pub fn export_contacts(&mut self, csv: bool, cx: &mut Context<Self>) {
        let (name, text) = if csv {
            ("contacts.csv", mail::contacts::to_csv(&self.people.list))
        } else {
            let all: String = self
                .people
                .list
                .iter()
                .map(mail::contacts::to_vcard)
                .collect();
            ("contacts.vcf", all)
        };
        let dir = self.download_dir();
        let count = self.people.list.len();
        // write on the background, the notice comes when it is done. An older export
        // stays, the new one gets a number
        let job = cx
            .background_executor()
            .spawn(async move { mail::attachments::save_new(&dir, name, text.as_bytes()) });
        cx.spawn(async move |this, cx| {
            let written = job.await;
            let _ = this.update(cx, |s, cx| {
                s.notice = Some(match written {
                    Ok(path) => tr!("{count} contacts saved in {path}", count = count, path = path.display()),
                    Err(e) => tr!("Export failed: {e}", e = format!("{:#}", e)),
                });
                cx.notify();
            });
        })
        .detach();
    }

    /// Pick a .vcf file and make a contact of every card in it.
    pub fn import_contacts(&mut self, cx: &mut Context<Self>) {
        if self.demo {
            return;
        }
        // the account of now: an other one can be picked while the file dialog is open
        let Some((_, handle)) = self.people_handle() else {
            self.notice = Some(tr!("Importing contacts: sign in to that account first").into());
            cx.notify();
            return;
        };
        let paths = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(tr!("Import").into()),
        });
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = paths.await else {
                return;
            };
            let Some(path) = paths.into_iter().next() else {
                return;
            };
            // reading and parsing off the ui thread, a slow disk froze the window
            let job = cx
                .background_executor()
                .spawn(async move { read_vcards(&path).map(|t| mail::contacts::from_vcard(&t)) });
            let cards = match job.await {
                Ok(c) => c,
                Err(why) => {
                    let _ = this.update(cx, |s, cx| {
                        s.notice = Some(why);
                        cx.notify();
                    });
                    return;
                }
            };
            let _ = this.update(cx, |s, cx| {
                if cards.is_empty() {
                    s.notice = Some(tr!("No contacts found in that file").into());
                    cx.notify();
                    return;
                }
                let n = cards.len();
                s.server_via(
                    handle,
                    tr!("Importing contacts"),
                    move |h| async move {
                        for c in &cards {
                            mail::contacts::create_contact(&h, c, None).await?;
                        }
                        Ok(())
                    },
                    move |shell, _, cx| {
                        shell.notice = Some(trn!(n, "{n} contact imported", "{n} contacts imported"));
                        shell.load_people(cx);
                    },
                    cx,
                );
            });
        })
        .detach();
    }
}

/// The text of a contacts file. The size counts while reading, the file can grow after
/// a look at its size.
fn read_vcards(path: &std::path::Path) -> Result<String, String> {
    use std::io::Read as _;
    let bad = |e: std::io::Error| tr!("That file can not be read: {e}", e = e);
    // looked at before the open too: opening a pipe waits for ever
    if !std::fs::metadata(path).map_err(bad)?.is_file() {
        return Err(tr!("That is not a file").into());
    }
    let max = mail::contacts::MAX_VCARD_BYTES;
    let mut raw = Vec::new();
    std::fs::File::open(path)
        .and_then(|f| f.take(max as u64 + 1).read_to_end(&mut raw))
        .map_err(bad)?;
    if raw.len() > max {
        return Err(tr!("That file is too big for contacts").into());
    }
    String::from_utf8(raw).map_err(|_| tr!("That file is not a contacts file (no UTF-8 text)").into())
}

/// A empty line looks like a fault, so say that the contact has no name.
pub(crate) fn shown_name(c: &Contact) -> &str {
    if c.display_name.trim().is_empty() { "(No name)" } else { &c.display_name }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_contacts_file_has_a_size_limit() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("a.vcf");
        std::fs::write(&file, "BEGIN:VCARD").unwrap();
        assert_eq!(read_vcards(&file).as_deref(), Ok("BEGIN:VCARD"));
        std::fs::write(&file, vec![b'x'; mail::contacts::MAX_VCARD_BYTES + 1]).unwrap();
        assert!(read_vcards(&file).is_err());
        assert!(read_vcards(dir.path()).is_err());
        assert!(read_vcards(&dir.path().join("none.vcf")).is_err());
    }

    #[test]
    fn search_looks_at_name_mail_and_company() {
        let c = Contact {
            display_name: "Jodie De Pestel".into(),
            emails: vec!["jdepestel@spotit.be".into()],
            company: "Spotit".into(),
            ..Contact::default()
        };
        assert!(matches(&c, "jodie"));
        assert!(matches(&c, "SPOTIT"));
        assert!(matches(&c, ""));
        assert!(!matches(&c, "gary"));
    }

    #[test]
    fn categories_once_and_sorted() {
        let c = |cats: &[&str]| Contact {
            categories: cats.iter().map(|s| s.to_string()).collect(),
            ..Contact::default()
        };
        let list = [c(&["Work", "family"]), c(&["Work"]), c(&[])];
        assert_eq!(super::categories_of(&list), ["family", "Work"]);
    }
}
