// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The one app entity. Owns settings, the session task and the mcp server.

mod create;
mod mail_list;
mod combined_conv;
pub(crate) mod oldest_first;

mod sessions;
mod fetching;
mod mcp_server;
mod header_image;

use lang::tr;
use mcp_server::policy_from;
pub(crate) use header_image::{decode_theme_picture, settings_header_image};

use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, RwLock};

use gpui::{
    AppContext as _, Context, Entity, FocusHandle, Subscription, Task, Window, WindowAppearance,
};
use gpui_kit::component::input::{InputEvent, InputState};
use mcp::{McpHandle, Policy};
use outlook_core::{Folder, MessageBody, MessageSummary, ObservedEndpoint, SessionState};
use session::{SessionConfig, SessionEvent, SessionHandle, TokenCache};
use settings::Settings;
use store::{DraftProposal, Store};
use tokio::runtime::Runtime;

use crate::outbox::PendingSend;
use crate::settings::Section;
use crate::sync::SyncStatus;

/// cap so a chatty page cannot grow this forever
const MAX_ENDPOINTS: usize = 500;
/// rows shown per folder, the list grows with Load more
pub const PAGE: u32 = 100;
/// at most this many mails for one "Load older mail": a busy box has hundreds a day,
/// the next click goes on from the oldest one
const OLDER_CAP: usize = 1000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum View {
    Mail,
    Calendar,
    People,
    Org,
    Drive,
    Todo,
    Stats,
    Settings(Section),
}

pub struct Paths {
    pub settings: PathBuf,
    pub profile: PathBuf,
    pub database: PathBuf,
    pub mcp_token: PathBuf,
    /// only used when there is no system keyring
    pub cache_key: PathBuf,
}

/// How the cache is protected, shown on the Storage page.
#[derive(Debug, Clone)]
pub struct CacheInfo {
    pub encrypted: bool,
    pub key_in_file: bool,
    pub note: String,
}

/// What the name field in the folder pane is for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FolderEditTarget {
    New { parent: Option<String> },
    Rename { id: String },
}

pub struct FolderEdit {
    pub target: FolderEditTarget,
    pub input: Entity<InputState>,
}

/// (found, new) of a server search, or why it failed
pub type ServerOutcome = Result<(usize, usize), String>;

pub struct Shell {
    pub settings: Settings,
    pub paths: Paths,
    pub view: View,
    /// what stays visible behind the settings popup, and comes back when it closes
    pub settings_behind: View,
    /// how far the settings popup is moved from the middle (x, y), and while it is
    /// dragged: where the mouse went down and the shift at that moment
    pub settings_shift: (f32, f32),
    pub settings_drag: Option<(gpui::Point<gpui::Pixels>, (f32, f32))>,
    /// the search field above the settings menu, and what makes it redraw
    pub settings_search: Option<Entity<gpui_kit::component::input::InputState>>,
    pub settings_search_sub: Option<gpui::Subscription>,
    /// the keyboard shortcuts page: its search, a key being pressed, a clash
    pub shortcuts_ui: crate::keymap::PageState,
    /// the "Your quotes" field of Settings > Signatures & templates
    pub quotes_area: Option<Entity<gpui_kit::component::input::TextareaState>>,
    /// what the last save of the contact groups said, shown in Settings
    pub(crate) groups_note: Option<String>,
    /// the same for the other From addresses
    pub(crate) senders_note: Option<String>,
    pub(crate) copies_note: Option<String>,
    pub(crate) quotes_note: Option<String>,
    /// the contact groups box of Settings > Calendar & contact accounts
    pub groups_area: Option<Entity<gpui_kit::component::input::TextareaState>>,
    /// the Send from box of Settings > Account: the account it was filled for and the box.
    /// The account is kept, a switch while it is open does not save it on the other one
    pub send_from_area: Option<(String, Entity<gpui_kit::component::input::TextareaState>)>,
    /// Settings > Account, automatic Cc and Bcc: the account and its two boxes
    pub auto_copy_areas: Option<(
        String,
        Entity<gpui_kit::component::input::TextareaState>,
        Entity<gpui_kit::component::input::TextareaState>,
    )>,
    pub session: SessionState,
    pub endpoints: BTreeSet<ObservedEndpoint>,
    /// the page of "Endpoints seen" in Settings > Developer, from 0
    pub endpoint_page: usize,
    /// folders a bulk action (empty, mark all read...) works on now, they show a spinner
    pub bulk_busy: std::collections::HashSet<String>,
    /// "Available offline" folders that fill now (or did), key: account and folder
    pub offline_jobs:
        std::collections::HashMap<String, std::sync::Arc<mail::offline::OfflineProgress>>,
    /// the server name of a folder with a label of its own, key: account and folder
    pub folder_real: std::collections::HashMap<String, String>,
    /// which coming meeting the chip at the top shows: 0 the next, the arrows step on
    pub meeting_offset: usize,
    /// what the search box finds outside the mail, see views/global_search.rs
    pub global: Option<crate::views::global_search::GlobalHits>,
    /// the Ctrl+K jump list, see views/jump_view.rs
    pub jump: crate::views::jump_view::JumpState,
    pub folders: Vec<Folder>,
    pub selected_folder: Option<String>,
    /// the folder was picked in Favorites, only that row is lit (see folder_pick)
    pub folder_from_fav: bool,
    /// how many To/Cc names fit on a line of the reader header, measured each paint
    pub(crate) people_fit: crate::views::people_fit::FitCell,
    /// the width of the reader header right of the picture, for the buttons that fit
    pub(crate) head_w: std::rc::Rc<std::cell::Cell<f32>>,
    /// the width of list and mail together, measured each paint
    pub(crate) split_w: std::rc::Rc<std::cell::Cell<f32>>,
    /// the sideways scroll of a wide mail, and the mail it belongs to (a new one
    /// starts at the left)
    pub(crate) mail_x: gpui::ScrollHandle,
    pub(crate) mail_x_key: std::cell::RefCell<Option<String>>,
    /// the place of the sideways bar in the last frame, per shell (pane.rs)
    pub(crate) mail_x_bar: std::cell::Cell<(gpui::Pixels, Option<gpui::Pixels>)>,
    /// when Sign in was clicked per account, the button says "Opening..." a while
    pub(crate) sign_in_clicked: std::collections::HashMap<String, std::time::Instant>,
    /// accounts whose sign-in bar was closed, it comes back after their next sign-in
    pub(crate) sign_in_hidden: std::collections::HashSet<String>,
    /// raised on every account switch: a late answer of an other account is dropped,
    /// also after a switch back to it (A, B, A)
    pub(crate) account_gen: u64,
    pub messages: Vec<MessageSummary>,
    /// All inboxes: the same mail in two accounts, searched once per list
    pub(crate) twins: std::cell::RefCell<crate::twins::Cache>,
    pub selected_message: Option<String>,
    /// full text of the selected message, None while loading or not opened yet
    pub body: Option<MessageBody>,
    pub body_loading: bool,
    pub search: Entity<InputState>,
    /// the search field in the account picker with many accounts
    pub account_menu_search: Entity<InputState>,
    /// the filter box above the folder tree
    pub folder_filter: Entity<InputState>,
    /// the filter above the folder table of Settings > Mailbox on the server
    pub storage_filter: Entity<InputState>,
    /// the search on the Add-ons page
    pub addon_filter: Entity<InputState>,
    /// the filter box shown, from the search button in the account header
    pub folder_filter_open: bool,
    /// the language the hints in the text boxes are in now, those are set only once
    pub hints_lang: &'static str,
    /// the list of Settings > Regional
    pub(crate) language_select: crate::settings::LanguageSelect,
    /// Some while a search is active, the list then shows these instead of the folder
    pub search_results: Option<Vec<MessageSummary>>,
    /// the newest local search while typing, older answers are dropped
    pub(crate) search_ticket: crate::search_run::SearchTicket,
    /// the AI that turns words into a search line
    pub(crate) search_ai: crate::search_ai::SearchAi,
    /// own read-only cache connection of the mail search
    pub(crate) search_reader: crate::search_run::SearchReader,
    /// the mail list builds only the rows on screen, this keeps their heights and scroll
    pub(crate) list_state: gpui::ListState,
    /// (folder or search, entries) of the list last frame, a change measures again
    pub(crate) list_shape: std::cell::Cell<(u64, u64)>,
    /// the open editor of Settings > Colour rules
    pub(crate) colour_edit: Option<crate::settings::ColourEdit>,
    /// the colour rules ready to match, made again when they change
    pub(crate) colour_set:
        std::cell::RefCell<Option<(Vec<settings::ColourRule>, std::rc::Rc<crate::colour_rules::ColourRules>)>>,
    /// the picked mails as a drag takes them, made once per frame by the list
    pub(crate) drag_cache: std::cell::RefCell<Option<std::rc::Rc<[String]>>>,
    /// the plain text body as the reader shows it, kept so a frame does not copy it
    pub(crate) plain_body: std::cell::RefCell<Option<(String, gpui::SharedString)>>,
    pub list_limit: u32,
    pub focus: FocusHandle,
    /// made-up data, no session, actions only change the local cache
    pub demo: bool,
    pub cache_info: CacheInfo,
    pub storage_stats: Option<store::StorageStats>,
    /// the local size of every account for Settings > Disk usage, None: being counted
    pub(crate) account_sizes: Option<Vec<crate::storage::AccountSize>>,
    pub(crate) system_appearance: WindowAppearance,
    /// Focused or Other when the inbox shows with focused inbox on
    pub focus_tab: store::Focus,
    pub inbox_id: Option<String>,
    /// ctrl/shift click selection, empty when only `selected_message` is selected
    pub selection: BTreeSet<String>,
    /// the last mail Shift went to, the next Shift+arrow goes on from there
    pub(crate) pick_end: Option<String>,
    /// attachments of the opened message
    pub attachments: Vec<mail::attachments::AttachmentInfo>,
    /// the opened html body as styled lines
    pub rich: Vec<mail::format::RichLine>,
    /// other messages of the opened conversation, oldest first
    pub thread: Vec<MessageSummary>,
    /// the open mail when it is not in the list (opened from the conversation)
    pub outside: Option<MessageSummary>,
    /// mails open in tabs above the reader, see mail_tabs.rs
    pub mail_tabs: crate::mail_tabs::MailTabs,
    /// folders open in tabs above the list, see views/folder_tabs.rs
    pub folder_tabs: crate::views::folder_tabs::FolderTabs,
    /// the scroll of the tab strip, and the (active tab, count) it was last scrolled for
    pub mail_tab_scroll: gpui::ScrollHandle,
    pub mail_tab_seen: std::cell::Cell<Option<(usize, usize)>>,
    /// the settings menu: its scroll and the page it was last scrolled to
    pub settings_nav_scroll: gpui::ScrollHandle,
    pub settings_nav_seen: std::cell::Cell<Option<crate::settings::Section>>,
    pub categories: Vec<mail::mailbox::Category>,
    pub pending_send: Option<PendingSend>,
    /// a spelling dictionary being downloaded (its code)
    pub(crate) dict_busy: Option<String>,
    /// a speech model for Dictate being downloaded
    pub(crate) speech_get: Option<crate::speech_get::SpeechGet>,
    /// "Add a dictionary...": the search field of the open picker
    pub(crate) dict_search: Option<(
        gpui::Entity<gpui_kit::component::input::InputState>,
        gpui::Subscription,
    )>,
    /// the last new-mail notification on the desktop, a next one soon after replaces it
    pub(crate) mail_note: Option<crate::mail_ops::MailNote>,
    /// the mails behind each notification with buttons, by its id
    pub(crate) note_mails: std::collections::HashMap<u32, crate::note_buttons::NoteMails>,
    pub(crate) note_turn: u64,
    /// an email link that came while the app was locked
    pub(crate) mailto_waits: Option<String>,
    /// the last click was in the mail list (not in the mail): ctrl+a picks all mails
    pub(crate) keys_on_list: bool,
    /// the pane that has the keys this frame, it gets the focus edge
    pub(crate) key_pane: crate::views::key_pane::KeyPane,
    /// the AI panel next to the mail, a click in it takes the keys from list and mail
    pub(crate) ai_focus: gpui::FocusHandle,
    /// the last click was in the conversation under the mail: the arrows go through that
    pub(crate) keys_on_thread: bool,
    /// mails sent while the account was offline, they go out when it is online again
    pub(crate) outbox: Vec<crate::outbox::Queued>,
    /// outbox rows (account, row) of mails on the way now: a load of the outbox may
    /// not take them in again, that sent them twice
    pub(crate) sending_rows: std::collections::HashSet<(String, i64)>,
    /// Settings > Mailbox on the server, and the quota for the bar under the folders
    pub(crate) mailbox_storage: crate::mailbox_storage::MailboxStorage,
    /// tries the outbox again every few minutes while mails wait
    pub(crate) outbox_timer: Option<Task<()>>,
    pub(crate) merge_run: crate::outbox::merge::MergeRun,
    /// the newest release on GitHub, see update_check
    pub(crate) update: crate::update_check::UpdateCheck,
    /// changes of mails that wait for the server, of every account (the status bar)
    pub(crate) pending_ops: Vec<store::PendingRow>,
    /// accounts whose waiting changes go to the server right now
    pub(crate) pending_replaying: std::collections::HashSet<String>,
    /// accounts whose cut off changes went in the queue already, see on_the_way
    pub(crate) pending_recovered: std::collections::HashSet<String>,
    /// tries the waiting changes again every few minutes
    pub(crate) pending_timer: Option<Task<()>>,
    pub folder_edit: Option<FolderEdit>,
    pub(crate) folder_edit_sub: Option<Subscription>,
    /// the open confirmation dialog
    pub dialog: Option<crate::dialog::Confirm>,
    /// sign out was asked without a cx, the observer turns it in the confirm dialog
    sign_out_asked: bool,
    /// the welcome popup of the first start is open
    pub(crate) onboarding: bool,
    /// the first account is on its way out, its files go in a moment
    pub(crate) removing_first: bool,
    /// goes up when the first account is removed: a late answer for the old one is dropped
    pub(crate) first_life: u32,
    /// accounts whose sign-in is deleted right now, they can not start till that is done
    pub(crate) signing_out: std::collections::HashSet<String>,
    /// when the whole folder tree was read last
    pub last_full_tree: Option<std::time::Instant>,
    pub cal: crate::calendar::CalState,
    pub people: crate::people::PeopleState,
    /// calendars and contacts of caldav / carddav servers
    pub dav: crate::caldav::DavState,
    pub org: crate::org::OrgState,
    /// the Statistics page
    pub stats: crate::stats::StatsState,
    /// well-known folders by id: 0 inbox, 1 drafts, 2 sent, 3 deleted, 4 junk, 5 archive
    pub folder_ranks: std::collections::HashMap<String, u32>,
    /// the Favorites and the account part of the folder pane are open
    pub favorites_open: bool,
    /// the "On this computer" part under the accounts (Local outbox, Local drafts)
    pub local_open: bool,
    pub tree_open: bool,
    pub bell: crate::bell::Bell,
    /// popups for new meeting invites, with the answer buttons
    pub invite_popup: crate::invite_popup::InvitePopups,
    /// which account is the active one, accounts::PRIMARY for the first
    pub active_id: String,
    /// the accounts that run in the background
    pub others: Vec<crate::accounts::AccountRt>,
    /// new mail of a background account, for the bell and the notifications
    pub news_owner: std::collections::HashMap<String, String>,
    /// .eml files open in a mail window, for their attachments (eml_open.rs)
    pub emls: Vec<(String, std::sync::Arc<Vec<u8>>)>,
    pub eml_seq: u64,
    /// an .eml that came while the app was locked
    pub eml_waits: Option<std::path::PathBuf>,
    /// is kopermail the program for .eml files, None: not asked yet
    pub eml_default: Option<bool>,
    /// mail id to its meeting and sender check, asked once per mail, see invite.rs
    pub invites: std::collections::HashMap<String, mail::extras::MailExtras>,
    /// the open "Propose new time" of a invite, see propose.rs
    pub(crate) propose: Option<crate::propose::ProposeForm>,
    /// the mail whose "Accept proposal" is on its way, against a double click
    pub(crate) proposal_moving: Option<String>,
    /// mails whose read receipt was answered (sent or not), see receipt.rs
    pub(crate) receipts_done: std::collections::HashSet<String>,
    /// mails being written as tabs in this window, see compose_tabs.rs
    pub compose_tabs: Vec<gpui::Entity<crate::compose::ComposeView>>,
    /// the tab shown, None: the mail list and the reading pane
    pub compose_active: Option<usize>,
    /// the ribbon shows the tabs of the open mail (Message...), false: Home/View/Help
    pub ribbon_compose: bool,
    /// asked for, made in the next frame
    pub pending_compose: Vec<crate::compose::ComposeInit>,
    /// the form of "add another mail account" (imap), open on the Account page
    pub imap_form: Option<crate::imap_form::ImapForm>,
    /// "Edit" of an account on the Account page
    pub account_edit: Option<crate::account_edit::AccountEdit>,
    /// the google client id form on the Account page
    pub google_form: Option<crate::google_signin::GoogleForm>,
    /// a google sign-in in the browser is going on: what it is waiting for
    pub google_wait: Option<String>,
    /// focus and keys of the popup on top (confirm, welcome, search folder)
    pub modal: crate::modal::ModalFocus,
    /// "Archived. Undo" and the like, one at a time
    pub undo: crate::undo::UndoState,
    /// unread mail in Other and its newest senders, shown on top of Focused
    pub other_summary: Option<(u32, Vec<String>)>,
    /// who mailed for the first time and waits on top of the inbox
    pub(crate) new_senders: crate::new_senders::NewSenders,
    /// the list is empty but there is mail: on the other tab or behind a filter
    pub empty_why: Option<crate::views::empty_why::EmptyWhy>,
    /// the glow of the logo in the empty reader, it breathes while the window is in front
    pub logo_glow: crate::ui::Glow,
    /// when the window in front last woke the outlook tab, see wake_session
    pub(crate) session_woken: Option<std::time::Instant>,
    /// when the app started
    pub(crate) created: std::time::Instant,
    /// the address field of "find a PGP key" on the PGP page
    pub pgp_lookup_input: Option<gpui::Entity<gpui_kit::component::input::InputState>>,
    /// the account the PGP page shows, None: the open one
    pub pgp_account: Option<String>,
    /// the PGP state of the open mail (encrypted, signed by)
    pub pgp_view: Option<crate::pgp_ui::PgpView>,
    /// mails that were encrypted and are opened in this session, by id
    pub(crate) sealed: std::collections::HashMap<String, crate::compose::Seal>,
    /// the S/MIME page and the S/MIME state of the open mail
    pub smime: crate::smime_store::SmimeState,
    /// text selected on the drawn mail: from and to (piece, character)
    pub mail_sel: Option<(crate::views::selection::Spot, crate::views::selection::Spot)>,
    /// a drag over the mail is going on, and where it started on the screen
    pub mail_drag: Option<gpui::Point<gpui::Pixels>>,
    /// the drag moved more than a click: a link under it does not open
    pub mail_dragged: bool,
    /// clicks of the last press on the mail: 2 selects a word, 3 the line
    pub mail_clicks: usize,
    /// window points of the press and of the mouse now, for the selection
    pub mail_pts: Option<(gpui::Point<gpui::Pixels>, gpui::Point<gpui::Pixels>)>,
    /// the selection as the last drawn frame worked it out (for copy)
    pub mail_sel_cell: std::rc::Rc<
        std::cell::Cell<Option<(crate::views::selection::Spot, crate::views::selection::Spot)>>,
    >,
    pub ai: crate::ai::AiState,
    /// the form on Settings > Gateway while that page is open
    pub gateway_form: Option<crate::settings::GatewayForm>,
    /// the Connections section of that page, read from the gateway while it is open
    pub gateway_stats: crate::settings::GatewayStatsState,
    /// the next added microsoft account runs its browser on the gateway
    pub new_via_gateway: bool,
    /// attachments saved in this session (message:attachment id), with where they went
    pub saved_files: std::collections::HashMap<String, std::path::PathBuf>,
    pub saving_files: std::collections::HashSet<String>,
    /// a signature or template open in the editor in Settings
    pub snippet_edit: Option<crate::settings::SnippetEdit>,
    /// the background picture of the top bar, made from the setting
    pub header_image: Option<std::sync::Arc<gpui::Image>>,
    /// the theme files and the gallery on github (Settings > Appearance)
    pub themes: crate::theme_files::ThemesState,
    /// date groups folded in the message list
    pub collapsed_groups: std::collections::HashSet<String>,
    /// the Filter and sort menus above the list
    pub list_filter: crate::list_view::ListFilter,
    /// only one sender or one subject (right click > Filter), None: all
    pub list_text_filter: Option<crate::list_view::TextFilter>,
    pub list_sort: crate::list_view::SortBy,
    /// newest (date) or A (text) first, the normal way; false turns it around
    pub list_desc: bool,
    /// the column view of the list: its measured width and a border drag
    pub list_cols: crate::views::list_columns::ColumnUi,
    /// the next meeting opened from above the ribbon (its id)
    pub meeting_panel: Option<String>,
    /// the local Outbox open over the status bar, see outbox_panel.rs
    pub outbox_panel: bool,
    /// drafts kept on this computer, see local_drafts.rs
    pub local: crate::local_drafts::LocalDrafts,
    /// the rail item just clicked: no tooltip on it until the mouse leaves it, else the
    /// tooltip stayed over the first lines of the page that opened
    pub rail_tip_off: Option<usize>,
    /// the rail item under the mouse, and the one that shows its label now (after a delay)
    pub rail_hovered: Option<usize>,
    pub rail_tip: Option<usize>,
    /// folder pane opened by hand while the window is narrow (it hides by itself there)
    pub(crate) folders_open_narrow: bool,
    /// the width of the folder pane, measured each frame: a cut folder name gets a tooltip
    pub folder_pane_size: crate::ui::SizeCell,
    /// a side panel being dragged wider and the save of the pane sizes that waits
    pub(crate) pane_ui: crate::views::pane_grip::PaneUi,
    /// the notifications panel of the bell is open, and what it shows
    pub bell_panel: bool,
    /// the search operators panel, the question mark beside the search box opens it
    pub search_help_open: bool,
    pub bell_filter: crate::bell::BellFilter,
    /// the other accounts with their folder tree open in the pane
    pub others_open: std::collections::HashSet<String>,
    /// per account the time of the last full sync without failed folders in this run:
    /// only reply reminders due before it are judged, the cache knows those replies
    pub(crate) synced_this_run: std::collections::HashMap<String, i64>,
    /// reply reminders not in the cache yet (it was busy when the send finished)
    pub(crate) pending_reminders: Vec<crate::reply_remind::Pending>,
    /// the OneDrive page: recent files
    pub drive: crate::drive::DriveState,
    /// the in-place archive in the folder pane (read only)
    pub archive: crate::archive::ArchiveState,
    /// opened outlook data files (.pst) in the folder pane, read only
    pub pst: crate::pst::PstState,
    pub search_folders: crate::search_folders::SearchFolderState,
    /// the To Do page: lists and tasks
    pub todo: crate::todo::TodoState,
    /// the screen lock (pin)
    pub lock: crate::lock::LockState,
    /// the search results come from the server, not the cache
    pub server_search: bool,
    /// found mails that the user moved or deleted, till the server took it
    pub gone_hits: crate::search_gone::GoneHits,
    /// the last read or unread click of a mail that has no answer yet
    pub(crate) read_clicks: crate::read_clicks::ReadClicks,
    /// the text of the server search that runs on the moment
    pub server_searching: Option<String>,
    /// how the last server search ended: the text, then (found, new) or the failure
    pub server_outcome: Option<(String, ServerOutcome)>,
    /// what the servers of the other accounts said for a search text (scope All)
    pub server_more: Option<crate::search_ops::OtherServers>,
    /// goes up with every Enter, a answer of a earlier Enter is not counted again
    pub server_gen: u64,
    /// mail whose sender details are open under the unverified warning
    pub verify_open: Option<String>,
    /// address of the link under the mouse in the reader, shown in the status bar
    pub hover_link: Option<String>,
    /// find in the open mail, see views/find.rs
    pub find: crate::views::find::FindState,
    pub main_tab: crate::views::MainTab,
    /// (name, address) of the signed in account
    pub account: Option<(String, String)>,
    /// profile photo of the account, None until it came (or when there is none)
    pub account_photo: Option<std::sync::Arc<crate::views::avatar::Pic>>,
    /// the timer that asks your own teams status again is running
    pub own_presence_timer: bool,
    /// sender photos by address, asked in the background
    pub photos: crate::views::avatar::Photos,
    /// directory profile and out of office for the hover card, work accounts only
    pub(crate) dir_cards: crate::hover_dir::DirCache,
    /// the teams dots of the reading pane
    pub(crate) dots: crate::presence_dots::DotCache,
    /// the picture viewer over the window, None when closed
    pub(crate) viewer: Option<gpui::Entity<crate::picviewer::PictureViewer>>,
    /// the preview of a PDF or text attachment, None when closed
    pub(crate) doc_viewer: Option<gpui::Entity<crate::docviewer::DocViewer>>,
    /// files of mails being written that are open in a viewer
    pub(crate) held_files: crate::compose::att_open::HeldFiles,
    /// mails of the list are being dragged: the tabs show that you can drop there
    pub(crate) rows_dragged: std::cell::Cell<bool>,
    /// the .mbox export that runs (or just ended)
    pub(crate) mbox_job: Option<crate::mbox_export::MboxJob>,
    /// the mail import that runs (or just ended)
    pub(crate) mail_import: Option<crate::mail_import::ImportJob>,
    /// accounts where a pass of the local rules runs now (fetching texts): no second one
    pub(crate) rules_busy: std::collections::HashSet<String>,
    /// small pictures of attachments under list rows
    pub thumbs: crate::views::thumbs::Thumbs,
    /// To/Cc of the reader shown in full
    pub header_expanded: bool,
    /// every attachment of the reader shown, not only the first ones
    pub attachments_all: bool,
    pub(crate) fetching_older: bool,
    /// the same for All inboxes. On its own: a click on a mail of an other account switches
    /// the open account there, and that load goes on
    pub(crate) fetching_older_all: bool,
    /// folders where the server had no older mail any more: no button there
    pub(crate) no_older: std::collections::HashSet<String>,
    /// the page of "Oldest on top" is on its way
    pub(crate) fetching_oldest: bool,
    /// the same for All inboxes, on its own like fetching_older_all
    pub(crate) fetching_oldest_all: bool,
    /// account and folder that are here from the first to the newest mail, see
    /// oldest_first.rs. Two imap accounts have the same id for their inbox
    pub(crate) whole_folders: std::collections::HashSet<(String, String)>,
    /// how often older mail came for a folder: each time a longer time (1, 2, 5, 10,
    /// then 30 days)
    pub(crate) older_presses: std::collections::HashMap<String, usize>,
    /// folders that got their one automatic "load older" already
    pub(crate) filled: std::collections::HashSet<String>,
    /// folders that got their newest page because they were opened, and when
    pub(crate) refreshed: std::collections::HashMap<String, std::time::Instant>,
    /// page of the folder list on the MCP settings page
    /// per account the page of its folder list in Settings > MCP
    pub mcp_folder_page: std::collections::HashMap<String, usize>,
    /// page of the Hidden folders list in Settings > Account
    pub hidden_folder_page: usize,
    /// the opened mail drawn as html
    pub mail_view: crate::mail_view::MailView,
    /// the size of the mail text, the slider in the status bar
    pub zoom_slider: gpui::Entity<gpui_kit::component::slider::SliderState>,
    /// waits till the slider rests, then the mail is drawn at the new size
    pub zoom_rest: Option<gpui::Task<()>>,
    pub(crate) renderer: crate::mail_view::SharedRenderer,
    /// window scale, the mail picture is drawn at it so it stays sharp
    pub(crate) scale: f32,
    /// width of the reading pane at the last paint, the mail is drawn at it
    pub(crate) reader_width: std::rc::Rc<std::cell::Cell<f32>>,
    /// the whole reading pane, also measured when no mail is open
    pub(crate) reader_pane_w: std::rc::Rc<std::cell::Cell<f32>>,
    /// pane width less the width of the mail in it (card, padding), from the last open mail
    pub(crate) reader_inset: std::rc::Rc<std::cell::Cell<f32>>,
    /// size of the title row above the mail list, a narrow one drops the labels
    pub(crate) list_title_size: crate::ui::SizeCell,
    pub(crate) forms: crate::mailbox_ui::Forms,
    /// messages per conversation in the shown folder, for the "3" badge
    pub thread_counts: std::collections::HashMap<String, usize>,
    /// conversations opened in the list (the chevron), not kept, gone on a other folder
    pub(crate) expanded_convs: std::collections::HashSet<String>,
    /// the folder the open conversations belong to
    pub(crate) expanded_in: Option<String>,
    /// mails shown under a opened conversation: mail id to its conversation id
    pub(crate) conv_children: std::collections::HashMap<String, String>,
    pub(crate) sync_timer: Option<Task<()>>,
    /// accounts with a inbox check on the way, never two at once for one account
    pub(crate) inbox_checks: std::collections::HashSet<String>,
    /// the IMAP IDLE watchers of the imap accounts
    pub(crate) push: crate::imap_push::Push,
    /// the translation of the open mail (DeepL or LibreTranslate)
    pub(crate) mt: crate::translate_view::MtState,
    /// the translation of selected mail text, in a card at the mouse
    pub(crate) sel_mt: Option<crate::sel_translate::SelMt>,
    /// fingerprint of settings.json like the app last read or wrote it, to see a
    /// change made outside the app before a save writes over it
    pub(crate) settings_seen: Option<u64>,
    /// changes of the app that could not be saved yet (file busy or unreadable), as a
    /// json patch for on top of the file once it can be saved
    pub(crate) settings_waiting: Option<serde_json::Value>,
    /// the language search under "Translate into" on Settings > Mail, while open
    pub(crate) mt_lang_pick:
        Option<(Entity<crate::langs::picker::LangPicker>, gpui::Subscription)>,
    /// the same list for the language of Dictate, under Compose & reply
    pub(crate) speech_lang_pick:
        Option<(Entity<crate::langs::picker::LangPicker>, gpui::Subscription)>,
    /// when a press next to that list closed it
    pub(crate) speech_lang_closed: Option<std::time::Instant>,
    /// mails already announced (bell, card, desktop): the fast inbox check and the full
    /// sync both saw the same new mail and it came twice
    pub(crate) announced: std::collections::HashSet<String>,
    /// the main window, for input fields filled after a server answer
    pub(crate) main_window: gpui::AnyWindowHandle,
    _subscriptions: Vec<Subscription>,
    pub drafts: Vec<DraftProposal>,
    pub mcp: Option<McpHandle>,
    /// the named mcp tokens, and the set the server checks (shared: a delete counts
    /// at once)
    pub mcp_tokens: Vec<mcp::NamedToken>,
    /// deleted, but the file could not be written: refused as long as the app runs
    pub(crate) mcp_revoked: Vec<mcp::AccessToken>,
    pub mcp_token_set: mcp::TokenSet,
    /// the mailboxes the server may read from, kept up to date with the accounts
    pub mcp_accounts: mcp::Accounts,
    /// the sessions the terminal version may borrow, kept up to date like the above
    pub link: mail::link::Registry,
    pub notice: Option<String>,
    /// the status lines of late (notices, sync), newest last; the panel above the status bar
    pub(crate) status_log: crate::views::status_log::StatusLog,
    pub sync: SyncStatus,
    /// one automatic sync per session start, after that the user clicks Sync
    pub(crate) auto_synced: bool,
    pub(crate) handle: Option<SessionHandle>,
    pub(crate) store: Arc<Mutex<Store>>,
    policy: Arc<RwLock<Policy>>,
    pub(crate) tokens: TokenCache,
    pub(crate) rt: Arc<Runtime>,
    pub(crate) session_task: Option<tokio::task::JoinHandle<()>>,
    pub(crate) pump: Option<Task<()>>,
}

impl Shell {
    pub fn discard_draft(&mut self, id: i64) {
        if let Ok(mut s) = self.store.lock()
            && let Err(e) = s.discard_draft(id)
        {
            self.notice = Some(tr!("Could not discard draft: {e}", e = e));
        }
        self.reload_from_store();
    }

    /// settings.json was changed outside the app since we read or wrote it (by hand,
    /// kopermail-tui, a script): that file is the base for the next change, else the
    /// save writes the old copy of memory over it. The lock stays the one of the app,
    /// lock_guard takes no lock changed outside the app either. False: do not save now
    fn take_outside_settings(&mut self) -> bool {
        use settings::on_disk::{self, OnDisk};
        match on_disk::check(&self.paths.settings, self.settings_seen) {
            OnDisk::Same => true,
            OnDisk::Changed(fresh, seen) => {
                tracing::info!("settings: the file was changed outside the app, that one is kept");
                // a change of the app that had to wait goes on top, else it was lost
                let fresh = on_disk::with_patch(*fresh, self.settings_waiting.as_ref());
                self.settings = on_disk::outside_base(fresh, &self.settings);
                self.settings_seen = Some(seen);
                true
            }
            // a editor that is still writing it: the next save takes it, the change of
            // now stays in memory till then
            OnDisk::Broken if on_disk::just_written(&self.paths.settings) => {
                self.notice = Some(
                    tr!("settings.json is being changed outside Kopermail, this change is saved later")
                        .into(),
                );
                false
            }
            OnDisk::Unreadable => {
                self.notice = Some(
                    tr!("settings.json can not be read now, this change is saved later").into(),
                );
                false
            }
            // a broken file that stays broken: it goes in a copy, the save goes on with
            // what the app has. No copy, no save: else that edit is gone for good
            OnDisk::Broken => match settings::keep_copy(&self.paths.settings, "broken") {
                Ok(copy) => {
                    self.notice = Some(tr!("settings.json was changed outside Kopermail but is not valid, that version is kept in {path}", path = copy.display()));
                    true
                }
                Err(e) => {
                    tracing::warn!("settings: the invalid file is not copied: {e}");
                    self.notice = Some(
                        tr!("settings.json is not valid and no copy could be made, fix the file; this change is saved later")
                            .into(),
                    );
                    false
                }
            },
        }
    }

    /// Apply a change, save it and push side effects (mcp policy, server on/off).
    pub fn update_settings(&mut self, change: impl FnOnce(&mut Settings), cx: &mut Context<Self>) {
        let before = self.settings.clone();
        let save = !self.demo && self.take_outside_settings();
        change(&mut self.settings);
        self.settings = std::mem::take(&mut self.settings).sanitized();
        crate::compose::set_dark_page(self.settings.mail.compose_dark_page);
        self.photos.set_off(!self.settings.general.show_photos);
        netproxy::set(self.settings.general.proxy());
        // the sign-in browser got its proxy at its start, it is not restarted here
        if before.general.proxy() != self.settings.general.proxy() {
            self.notice = Some(crate::settings::PROXY_RESTART.into());
        }
        // the demo works on defaults in memory, the real file stays as it is
        if save {
            match settings::on_disk::save_seen(&self.paths.settings, &self.settings) {
                Ok(seen) => {
                    self.settings_seen = Some(seen);
                    self.settings_waiting = None;
                }
                Err(e) => self.notice = Some(tr!("Settings not saved: {e}", e = e)),
            }
        } else if !self.demo {
            // not saved now: keep what changed, it goes on top of the file later
            if let Some(patch) = settings::on_disk::change_patch(&before, &self.settings) {
                match self.settings_waiting.as_mut() {
                    Some(waiting) => settings::on_disk::apply_patch(waiting, &patch),
                    None => self.settings_waiting = Some(patch),
                }
            }
        }
        if !self.demo && before.lock != self.settings.lock {
            crate::lock_guard::store(&self.paths.settings, &self.settings.lock);
        }
        if before.shortcuts != self.settings.shortcuts {
            crate::keymap::apply(&self.settings.shortcuts, cx);
        }
        if before.general.language != self.settings.general.language {
            lang::set(self.settings.general.language.as_deref());
            gpui_kit::component::set_locale(lang::library_code());
            // the groups of the list are kept on their name, that one is an other now
            self.collapsed_groups.clear();
            // the recent picks of ctrl+k keep their text, so in the old language
            self.jump.forget_recent();
            crate::app_menu::set_menus(cx);
            cx.refresh_windows();
        }
        if before.developer != self.settings.developer {
            crate::devlog::set_level(self.settings.developer.level());
            crate::devlog::set_file(self.settings.developer.log_to_file, &self.log_dir());
        }
        if before.appearance != self.settings.appearance {
            crate::theme::apply(&self.settings.appearance, self.system_appearance, cx);
        }
        self.refresh_policy();
        let mcp_changed = before.mcp.enabled != self.settings.mcp.enabled
            || before.mcp.port != self.settings.mcp.port;
        if mcp_changed {
            self.mcp = None;
            if self.settings.mcp.enabled {
                self.start_mcp(cx);
            }
        }
        cx.notify();
    }

    /// The profile photo for the top bar. Quiet when it fails, the initials stay then.
    pub fn load_account_photo(&mut self, cx: &mut Context<Self>) {
        let Some(h) = self.handle.clone() else {
            return;
        };
        // the dot of your own teams status comes with it
        self.want_own_presence(cx);
        let task = self.rt.spawn(async move { mail::my_photo(&h).await });
        cx.spawn(async move |this, cx| {
            let bytes = match task.await {
                Ok(Ok(Some(b))) => b,
                Ok(Ok(None)) => return,
                Ok(Err(e)) => {
                    tracing::debug!("account photo: {e:#}");
                    return;
                }
                Err(_) => return,
            };
            let Some(img) = crate::views::avatar::to_pic(&bytes) else {
                return;
            };
            let _ = this.update(cx, |shell, cx| {
                shell.account_photo = Some(img);
                cx.notify();
            });
        })
        .detach();
    }

    pub fn log_dir(&self) -> std::path::PathBuf {
        self.paths
            .database
            .parent()
            .map(crate::devlog::log_dir)
            .unwrap_or_default()
    }

    fn sync_token_set(&self) {
        *self
            .mcp_token_set
            .write()
            .unwrap_or_else(|e| e.into_inner()) =
            self.valid_mcp_tokens().into_iter().map(|t| t.token).collect();
    }

    /// The tokens without the ones deleted here that the file still has
    fn valid_mcp_tokens(&self) -> Vec<mcp::NamedToken> {
        self.mcp_tokens.iter().filter(|t| !self.mcp_revoked.contains(&t.token)).cloned().collect()
    }
}

/// the picture file the user picks, at most this big
const MAX_PICTURE_FILE: u64 = 10 * 1024 * 1024;
/// width and height of a picked picture, at most
const MAX_PICTURE_SIDE: u32 = 8000;
/// the strip the app keeps, it is small: a bigger file there was not made by us
const MAX_STRIP_FILE: u64 = 2 * 1024 * 1024;
