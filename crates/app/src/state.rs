// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The one app entity. Owns settings, the session task and the mcp server.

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
    /// the contact groups box of Settings > Mail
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
    /// the sideways scroll of a wide mail, and the mail it belongs to (a new one
    /// starts at the left)
    pub(crate) mail_x: gpui::ScrollHandle,
    pub(crate) mail_x_key: std::cell::RefCell<Option<String>>,
    /// when Sign in was clicked per account, the button says "Opening..." a while
    pub(crate) sign_in_clicked: std::collections::HashMap<String, std::time::Instant>,
    /// accounts whose sign-in bar was closed, it comes back after their next sign-in
    pub(crate) sign_in_hidden: std::collections::HashSet<String>,
    /// raised on every account switch: a late answer of an other account is dropped,
    /// also after a switch back to it (A, B, A)
    pub(crate) account_gen: u64,
    pub messages: Vec<MessageSummary>,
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
    /// mails sent while the account was offline, they go out when it is online again
    pub(crate) outbox: Vec<crate::outbox::Queued>,
    /// outbox rows (account, row) of mails on the way now: a load of the outbox may
    /// not take them in again, that sent them twice
    pub(crate) sending_rows: std::collections::HashSet<(String, i64)>,
    /// Settings > Mailbox on the server, and the quota for the bar under the folders
    pub(crate) mailbox_storage: crate::mailbox_storage::MailboxStorage,
    /// tries the outbox again every few minutes while mails wait
    pub(crate) outbox_timer: Option<Task<()>>,
    /// the newest release on GitHub, see update_check
    pub(crate) update: crate::update_check::UpdateCheck,
    /// changes of mails that wait for the server, of every account (the status bar)
    pub(crate) pending_ops: Vec<store::PendingRow>,
    /// accounts whose waiting changes go to the server right now
    pub(crate) pending_replaying: std::collections::HashSet<String>,
    /// tries the waiting changes again every few minutes
    pub(crate) pending_timer: Option<Task<()>>,
    pub folder_edit: Option<FolderEdit>,
    pub(crate) folder_edit_sub: Option<Subscription>,
    pub collapsed: BTreeSet<String>,
    /// the open confirmation dialog
    pub dialog: Option<crate::dialog::Confirm>,
    /// sign out was asked without a cx, the observer turns it in the confirm dialog
    sign_out_asked: bool,
    /// the welcome popup of the first start is open
    pub(crate) onboarding: bool,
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
    /// in the combined inbox: which account a mail is from
    pub mail_owner: std::collections::HashMap<String, String>,
    /// .eml files open in a mail window, for their attachments (eml_open.rs)
    pub emls: Vec<(String, std::sync::Arc<Vec<u8>>)>,
    pub eml_seq: u64,
    /// an .eml that came while the app was locked
    pub eml_waits: Option<std::path::PathBuf>,
    /// is kopermail the program for .eml files, None: not asked yet
    pub eml_default: Option<bool>,
    /// mail id to its meeting and sender check, asked once per mail, see invite.rs
    pub invites: std::collections::HashMap<String, mail::extras::MailExtras>,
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
    /// the list is empty but there is mail: on the other tab or behind a filter
    pub empty_why: Option<crate::views::empty_why::EmptyWhy>,
    /// the glow of the logo in the empty reader, it breathes while the window is in front
    pub logo_glow: crate::ui::Glow,
    /// the address field of "find a PGP key" on the PGP page
    pub pgp_lookup_input: Option<gpui::Entity<gpui_kit::component::input::InputState>>,
    /// the account the PGP page shows, None: the open one
    pub pgp_account: Option<String>,
    /// the PGP state of the open mail (encrypted, signed by)
    pub pgp_view: Option<crate::pgp_ui::PgpView>,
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
    /// the text of the server search that runs on the moment
    pub server_searching: Option<String>,
    /// how the last server search ended: the text, then (found, new) or the failure
    pub server_outcome: Option<(String, ServerOutcome)>,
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
    /// folders where the server had no older mail any more: no button there
    pub(crate) no_older: std::collections::HashSet<String>,
    /// how often older mail came for a folder: each time a longer time (1, 2, 5, 10,
    /// then 30 days)
    pub(crate) older_presses: std::collections::HashMap<String, usize>,
    /// folders that got their one automatic "load older" already
    pub(crate) filled: std::collections::HashSet<String>,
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
    /// the language search under "Translate into" on Settings > Mail, while open
    pub(crate) mt_lang_pick:
        Option<(Entity<crate::langs::picker::LangPicker>, gpui::Subscription)>,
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

/// For the mcp server: the pictures of the text of a mail the reader showed lately,
/// out of memory (only the last few mails, gone with a lock or a account removed).
/// The server checks the folder is allowed before it asks
fn mcp_pictures() -> mcp::PictureSource {
    std::sync::Arc::new(|id: &str| {
        let (list, pics) = mail::attachments::recall_pictures(id)?;
        let bare = |c: &str| c.trim().trim_start_matches('<').trim_end_matches('>').to_owned();
        Some(
            pics.into_iter()
                .map(|(cid, bytes)| {
                    let info = list.iter().find(|a| a.content_id.as_deref().map(bare).as_deref() == Some(bare(&cid).as_str()));
                    mcp::MemPicture {
                        name: info.map(|a| a.name.clone()).unwrap_or_default(),
                        content_type: info.map(|a| a.content_type.clone()).unwrap_or_default(),
                        content_id: cid,
                        bytes,
                    }
                })
                .collect(),
        )
    })
}

impl Shell {
    // everything the window needs at start, a struct for it would only move the list
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        settings: Settings,
        paths: Paths,
        store: Store,
        cache_info: CacheInfo,
        rt: Arc<Runtime>,
        demo: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let policy = policy_from(&settings);
        let zoom_slider = crate::mail_zoom::slider(settings.mail.text_zoom, cx);
        let search = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("Search")
                // esc empties the box, that leaves the search like in outlook
                .clean_on_escape()
        });
        let account_menu_search =
            cx.new(|cx| InputState::new(window, cx).placeholder("Search an account"));
        let folder_filter = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("Filter folders")
                .clean_on_escape()
        });
        // each letter filters the tree at once
        cx.observe(&folder_filter, |_, _, cx| cx.notify()).detach();
        cx.observe_window_activation(window, |this: &mut Self, window, cx| {
            let software = window.gpu_specs().is_some_and(|g| g.is_software_emulated);
            this.logo_glow = this.logo_glow.after(window.is_window_active(), software);
            cx.notify();
        })
        .detach();
        let storage_filter = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("Filter folders")
                .clean_on_escape()
        });
        // a other filter starts at the first page again
        cx.subscribe(&storage_filter, |this: &mut Self, _, ev: &InputEvent, cx| {
            if matches!(ev, InputEvent::Change) {
                this.mailbox_storage.view.page = 0;
                cx.notify();
            }
        })
        .detach();
        let addon_filter = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("Search add-ons")
                .clean_on_escape()
        });
        cx.observe(&addon_filter, |_, _, cx| cx.notify()).detach();
        let subscription =
            cx.subscribe_in(&search, window, |this, state, ev: &InputEvent, _, cx| {
                let text = state.read(cx).value().to_string();
                match ev {
                    InputEvent::Change => {
                        this.search_typed(&text, cx);
                        cx.notify();
                    }
                    // enter runs a line of the AI, else searches the server
                    InputEvent::PressEnter { .. } => {
                        // the panel under the box goes, the results show
                        if let Some(g) = this.global.as_mut() {
                            g.hidden = true;
                        }
                        if !this.run_pending_ai_search(&text, cx) {
                            this.search_server(text, cx);
                        }
                        // the header shows at once that the server is asked
                        cx.notify();
                    }
                    _ => {}
                }
            });
        // a mail in the undo send window must not get lost when the app closes
        let on_quit = cx.on_app_quit(|this: &mut Self, _| {
            // a downloaded update goes in when this process is gone (windows installer)
            crate::self_update::update_at_close();
            this.send_pending_blocking();
            // reminders the busy cache did not take yet, now it may wait
            this.flush_reply_reminders(true);
            // render browsers and their profile dirs in the temp dir away
            let _rt = this.rt.enter();
            this.renderer.shutdown();
            async {}
        });
        // closing the main window drops the shell before any quit hook runs
        let on_release = cx.on_release(|this: &mut Self, _| {
            crate::self_update::update_at_close();
            this.send_pending_blocking();
            // reminders the busy cache did not take yet, now it may wait
            this.flush_reply_reminders(true);
            let _rt = this.rt.enter();
            this.renderer.shutdown();
        });
        // the account menu asks sign out without a cx: confirm it here
        let on_sign_out = cx.observe_self(|this: &mut Self, cx| {
            if std::mem::take(&mut this.sign_out_asked) {
                this.ask_sign_out(cx);
            }
        });
        let mut shell = Self {
            settings,
            paths,
            view: View::Mail,
            settings_behind: View::Mail,
            settings_shift: (0., 0.),
            settings_drag: None,
            settings_search: None,
            settings_search_sub: None,
            shortcuts_ui: Default::default(),
            quotes_area: None,
            groups_area: None,
            send_from_area: None,
            auto_copy_areas: None,
            session: SessionState::Idle,
            endpoints: BTreeSet::new(),
            endpoint_page: 0,
            bulk_busy: Default::default(),
            offline_jobs: Default::default(),
            folder_real: Default::default(),
            meeting_offset: 0,
            global: None,
            jump: Default::default(),
            folders: Vec::new(),
            selected_folder: None,
            folder_from_fav: false,
            people_fit: Default::default(),
            head_w: std::rc::Rc::new(std::cell::Cell::new(1000.)),
            mail_x: gpui::ScrollHandle::new(),
            mail_x_key: std::cell::RefCell::new(None),
            sign_in_clicked: Default::default(),
            sign_in_hidden: Default::default(),
            account_gen: 0,
            messages: Vec::new(),
            selected_message: None,
            body: None,
            body_loading: false,
            search,
            account_menu_search,
            folder_filter,
            storage_filter,
            addon_filter,
            folder_filter_open: false,
            search_results: None,
            search_ticket: Default::default(),
            search_ai: Default::default(),
            search_reader: Default::default(),
            list_state: gpui::ListState::new(0, gpui::ListAlignment::Top, gpui::px(600.)),
            list_shape: Default::default(),
            colour_set: Default::default(),
            colour_edit: None,
            drag_cache: Default::default(),
            plain_body: Default::default(),
            list_limit: PAGE,
            focus: cx.focus_handle(),
            demo,
            cache_info,
            storage_stats: None,
            account_sizes: None,
            system_appearance: window.appearance(),
            focus_tab: store::Focus::Focused,
            inbox_id: None,
            selection: BTreeSet::new(),
            attachments: Vec::new(),
            rich: Vec::new(),
            thread: Vec::new(),
            outside: None,
            mail_tabs: Default::default(),
            folder_tabs: Default::default(),
            mail_tab_scroll: gpui::ScrollHandle::new(),
            mail_tab_seen: std::cell::Cell::new(None),
            settings_nav_scroll: gpui::ScrollHandle::new(),
            settings_nav_seen: std::cell::Cell::new(None),
            categories: Vec::new(),
            pending_send: None,
            dict_busy: None,
            dict_search: None,
            mail_note: None,
            note_mails: Default::default(),
            note_turn: 0,
            mailto_waits: None,
            keys_on_list: false,
            outbox: Vec::new(),
            sending_rows: Default::default(),
            mailbox_storage: Default::default(),
            outbox_timer: None,
            update: Default::default(),
            pending_ops: Vec::new(),
            pending_replaying: Default::default(),
            pending_timer: None,
            folder_edit: None,
            folder_edit_sub: None,
            collapsed: BTreeSet::new(),
            dialog: None,
            sign_out_asked: false,
            onboarding: false,
            last_full_tree: None,
            cal: Default::default(),
            people: Default::default(),
            dav: Default::default(),
            org: Default::default(),
            stats: Default::default(),
            folder_ranks: Default::default(),
            favorites_open: true,
            local_open: true,
            tree_open: true,
            bell: Default::default(),
            invite_popup: Default::default(),
            active_id: crate::accounts::PRIMARY.to_owned(),
            others: Vec::new(),
            mail_owner: Default::default(),
            emls: Vec::new(),
            eml_seq: 0,
            eml_waits: None,
            eml_default: None,
            invites: Default::default(),
            receipts_done: Default::default(),
            compose_tabs: Vec::new(),
            compose_active: None,
            ribbon_compose: false,
            pending_compose: Vec::new(),
            imap_form: None,
            account_edit: None,
            google_form: None,
            google_wait: None,
            modal: crate::modal::ModalFocus::new(cx),
            undo: Default::default(),
            other_summary: None,
            empty_why: None,
            logo_glow: crate::ui::Glow::SHORT,
            pgp_lookup_input: None,
            pgp_account: None,
            pgp_view: None,
            smime: Default::default(),
            mail_sel: None,
            mail_drag: None,
            mail_dragged: false,
            mail_clicks: 0,
            mail_pts: None,
            mail_sel_cell: Default::default(),
            ai: Default::default(),
            gateway_form: None,
            gateway_stats: Default::default(),
            new_via_gateway: false,
            saved_files: Default::default(),
            saving_files: Default::default(),
            snippet_edit: None,
            header_image: None,
            themes: crate::theme_files::ThemesState::default(),
            collapsed_groups: Default::default(),
            list_filter: Default::default(),
            list_text_filter: None,
            list_sort: Default::default(),
            list_desc: true,
            list_cols: Default::default(),
            meeting_panel: None,
            outbox_panel: false,
            local: Default::default(),
            others_open: Default::default(),
            synced_this_run: Default::default(),
            pending_reminders: Vec::new(),
            drive: Default::default(),
            archive: Default::default(),
            pst: Default::default(),
            search_folders: Default::default(),
            todo: Default::default(),
            lock: Default::default(),
            rail_tip_off: None,
            rail_hovered: None,
            rail_tip: None,
            folders_open_narrow: false,
            folder_pane_size: Default::default(),
            pane_ui: Default::default(),
            bell_panel: false,
            search_help_open: false,
            bell_filter: Default::default(),
            server_search: false,
            server_searching: None,
            server_outcome: None,
            hover_link: None,
            find: Default::default(),
            main_tab: crate::views::MainTab::Home,
            account: None,
            account_photo: None,
            own_presence_timer: false,
            photos: Default::default(),
            dir_cards: Default::default(),
            dots: Default::default(),
            viewer: None,
            doc_viewer: None,
            held_files: Default::default(),
            rows_dragged: Default::default(),
            mbox_job: None,
            mail_import: None,
            rules_busy: Default::default(),
            thumbs: Default::default(),
            header_expanded: false,
            attachments_all: false,
            fetching_older: false,
            no_older: Default::default(),
            older_presses: Default::default(),
            filled: std::collections::HashSet::new(),
            mcp_folder_page: Default::default(),
            hidden_folder_page: 0,
            mail_view: crate::mail_view::MailView::default(),
            zoom_slider,
            zoom_rest: None,
            renderer: std::sync::Arc::default(),
            scale: window.scale_factor(),
            reader_width: std::rc::Rc::new(std::cell::Cell::new(
                crate::mail_view::MAIL_WIDTH as f32,
            )),
            reader_pane_w: std::rc::Rc::new(std::cell::Cell::new(0.)),
            reader_inset: std::rc::Rc::new(std::cell::Cell::new(crate::mail_view::READER_INSET)),
            list_title_size: crate::ui::SizeCell::default(),
            forms: crate::mailbox_ui::Forms::default(),
            thread_counts: std::collections::HashMap::new(),
            expanded_convs: std::collections::HashSet::new(),
            expanded_in: None,
            conv_children: std::collections::HashMap::new(),
            sync_timer: None,
            inbox_checks: std::collections::HashSet::new(),
            push: Default::default(),
            mt: Default::default(),
            mt_lang_pick: None,
            announced: std::collections::HashSet::new(),
            main_window: window.window_handle(),
            _subscriptions: vec![subscription, on_quit, on_release, on_sign_out],
            drafts: Vec::new(),
            mcp: None,
            mcp_tokens: Vec::new(),
            mcp_token_set: Default::default(),
            mcp_accounts: Default::default(),
            link: Default::default(),
            notice: None,
            status_log: Default::default(),
            sync: SyncStatus::Idle,
            auto_synced: false,
            handle: None,
            store: Arc::new(Mutex::new(store)),
            policy: Arc::new(RwLock::new(policy)),
            tokens: TokenCache::default(),
            rt,
            session_task: None,
            pump: None,
        };
        shell.photos.set_off(!shell.settings.general.show_photos);
        shell.header_image = settings_header_image(&shell.settings);
        crate::perf::step("shell fields");
        shell.reload_from_store();
        crate::perf::step("reload from store");
        // keyboard shortcuts work from the start, without a click first
        window.focus(&shell.focus, cx);
        if shell.settings.mcp.enabled {
            shell.start_mcp(cx);
        }
        shell.start_renderer_upkeep();
        shell.start_image_sweep(cx);
        shell.start_link();
        crate::perf::step("shell side jobs");
        shell
    }

    pub fn reload_from_store(&mut self) {
        self.empty_why = None;
        // an archive folder is not in the cache, its list comes from the server
        if self.in_archive() {
            return;
        }
        // a search folder runs over all folders, it has its own list
        if self.in_search_folder() {
            self.reload_search_folder();
            return;
        }
        if self.in_local_box() {
            // Outbox and Local drafts live only here, not in the cache of a account
            self.messages = self.local_box_rows();
            self.thread_counts.clear();
            self.conv_children.clear();
            self.other_summary = None;
            return;
        }
        if self.selected_folder.as_deref() == Some(crate::accounts::ALL_INBOXES) {
            // the combined inbox: the folders still of the active account
            if let Ok(store) = self.store.lock() {
                self.folders = crate::folder_labels::labeled(
                    store.folders().unwrap_or_default(),
                    &self.active_id,
                    &self.settings.general.folder_labels,
                    &mut self.folder_real,
                );
                self.inbox_id = store.folder_by_rank(0).ok().flatten();
            }
            // the line of Other is from one inbox, it stayed here from the folder before
            self.other_summary = None;
            self.messages = self.all_inboxes(self.shown_limit());
            self.thread_counts.clear();
            self.conv_children.clear();
            let before = self.messages.len();
            self.apply_list_view();
            self.note_empty_why(before);
            return;
        }
        let Ok(store) = self.store.lock() else { return };
        self.folders = crate::folder_labels::labeled(
            store.folders().unwrap_or_default(),
            &self.active_id,
            &self.settings.general.folder_labels,
            &mut self.folder_real,
        );
        self.drafts = store.draft_proposals().unwrap_or_default();
        self.inbox_id = store.folder_by_rank(0).ok().flatten();
        self.folder_ranks = store
            .folder_ranks()
            .unwrap_or_default()
            .into_iter()
            .collect();
        if self.selected_folder.is_none() {
            self.selected_folder = self.folders.first().map(|f| f.id.clone());
        }
        let focus = self.list_focus();
        // on Focused: the unread of Other, for its line on top of the list
        self.other_summary = match (&self.selected_folder, focus) {
            (Some(id), store::Focus::Focused) => {
                store.other_unread(id).ok().filter(|(n, _)| *n > 0)
            }
            _ => None,
        };
        self.messages = match &self.selected_folder {
            Some(id) => store
                .messages_in(id, focus, self.shown_limit())
                .unwrap_or_default(),
            None => Vec::new(),
        };
        self.thread_counts.clear();
        self.conv_children.clear();
        // open conversations are of one folder, a other folder starts closed
        if self.expanded_in != self.selected_folder {
            self.expanded_convs.clear();
            self.expanded_in = self.selected_folder.clone();
        }
        let grouped = self.settings.mail.conversation_view;
        if grouped {
            let (list, counts) =
                crate::views::group_conversations(std::mem::take(&mut self.messages));
            // also count the mails in Sent and other folders, like outlook
            let convs: Vec<String> = list
                .iter()
                .map(|m| m.conversation_id.clone())
                .filter(|c| !c.is_empty())
                .collect();
            let everywhere = store.conversation_counts(&convs).unwrap_or_default();
            self.messages = list;
            self.thread_counts = crate::views::conv::merge_counts(&counts, &everywhere);
        }
        drop(store);
        let before = self.messages.len();
        self.apply_list_view();
        self.note_empty_why(before);
        if grouped && !self.expanded_convs.is_empty() {
            // after sort and filter, so the opened mails stay right under their row
            let Ok(store) = self.store.lock() else { return };
            let (list, children) = crate::views::conv::expand_conversations(
                std::mem::take(&mut self.messages),
                &self.expanded_convs,
                |conv| store.conversation_newest(conv).unwrap_or_default(),
            );
            self.messages = list;
            self.conv_children = children;
        }
    }

    /// The chevron or count on a row: open or close that conversation in the list.
    pub(crate) fn toggle_conversation(&mut self, conv: &str, cx: &mut Context<Self>) {
        if conv.is_empty() {
            return;
        }
        self.expanded_convs = crate::views::conv::toggled(&self.expanded_convs, conv);
        self.expanded_in = self.selected_folder.clone();
        self.reload_from_store();
        cx.notify();
    }

    /// Sent and Drafts show who it goes to, not who sent it (that is me).
    pub fn list_shows_to(&self) -> bool {
        let Some(id) = &self.selected_folder else {
            return false;
        };
        matches!(self.folder_ranks.get(id), Some(1 | 2))
    }

    /// How many mails the list reads from the cache. With a sender or subject filter
    /// all of the folder, else a filter on the first page of 100 shows only a few.
    pub(crate) fn shown_limit(&self) -> u32 {
        if self.list_text_filter.is_some() {
            store::MAX_LIST
        } else {
            self.list_limit
        }
    }

    /// The Filter and sort menus on the loaded list.
    pub(crate) fn apply_list_view(&mut self) {
        use crate::list_view::{ListFilter, SortBy};
        if let Some(t) = &self.list_text_filter {
            self.messages.retain(|m| t.keeps(m));
        }
        if self.list_filter == ListFilter::All && self.list_sort == SortBy::Date && self.list_desc {
            return;
        }
        let me = self
            .account
            .as_ref()
            .map(|a| a.1.clone())
            .unwrap_or_default();
        let show_to = self.list_shows_to();
        self.messages = crate::list_view::apply(
            std::mem::take(&mut self.messages),
            self.list_filter,
            &me,
            self.list_sort,
            self.list_desc,
            show_to,
        );
    }

    /// Focused/Other only applies to the inbox and only with the setting on.
    pub fn list_focus(&self) -> store::Focus {
        // All inboxes is an inbox too: Focused and Other there as well
        let in_inbox = (self.inbox_id.is_some() && self.selected_folder == self.inbox_id)
            || self.selected_folder.as_deref() == Some(crate::accounts::ALL_INBOXES);
        // an imap or pop account can have it off on its own
        let account_on = self.settings.local_mail.focus_on(&self.active_id)
            || self.selected_folder.as_deref() == Some(crate::accounts::ALL_INBOXES);
        if self.settings.mail.focused_inbox && account_on && in_inbox {
            self.focus_tab
        } else {
            store::Focus::All
        }
    }

    /// The messages an action is about: the multi selection, or else the opened one.
    pub fn targets(&self) -> Vec<String> {
        // the rows of Outbox and Local drafts are no server mails, no action may reach
        // the server with their ids
        if self.in_local_box() {
            return Vec::new();
        }
        if self.selection.len() > 1 {
            self.selection.iter().cloned().collect()
        } else {
            self.selected_message.iter().cloned().collect()
        }
    }

    pub fn select_folder(&mut self, id: String) {
        self.selected_folder = Some(id);
        // a favorite click sets it again after this, all else lights the tree row
        self.folder_from_fav = false;
        self.selected_message = None;
        self.selection.clear();
        self.body = None;
        self.rich.clear();
        self.attachments.clear();
        self.thread.clear();
        self.list_limit = PAGE;
        // a sender or subject filter is about the mails of the folder it was set in
        self.list_text_filter = None;
        // a folder click leaves the search, the box empties on the next frame
        self.leave_search_state();
        self.search_ai.clear_box = true;
        self.folder_edit = None;
        self.reload_from_store();
    }

    /// What the list shows now: search results or the selected folder.
    pub fn visible_messages(&self) -> &[MessageSummary] {
        self.search_results.as_deref().unwrap_or(&self.messages)
    }

    pub fn selected(&self) -> Option<&MessageSummary> {
        let id = self.selected_message.as_ref()?;
        // a mail of the conversation can be in another folder (Sent...): not in the list
        self.visible_messages()
            .iter()
            .find(|m| &m.id == id)
            .or_else(|| self.thread.iter().find(|m| &m.id == id))
            .or_else(|| self.outside.as_ref().filter(|m| &m.id == id))
    }

    /// More rows: first what the cache has, then older mail from the server.
    pub fn load_more(&mut self, cx: &mut Context<Self>) {
        let before = self.messages.len();
        self.list_limit = (self.list_limit + PAGE).min(store::MAX_LIST);
        self.reload_from_store();
        if self.messages.len() <= before {
            self.fetch_older(cx);
        }
    }

    /// How many days the next "Load older mail" of this folder asks.
    pub(crate) fn older_days(&self, folder: &str) -> u32 {
        mail::older_days(self.older_presses.get(folder).copied().unwrap_or(0))
    }

    /// The mail before the oldest one in the cache, for the shown folder: a time of
    /// days, longer each time.
    pub fn fetch_older(&mut self, cx: &mut Context<Self>) {
        let Some(folder) = self.selected_folder.clone() else {
            return;
        };
        // all inboxes is no folder on a server, every account fetches its own inbox
        if folder == crate::accounts::ALL_INBOXES {
            self.fetch_older_all(cx);
            return;
        }
        if self.handle.is_none()
            || self.fetching_older
            || self.in_archive()
            || self.in_search_folder()
        {
            return;
        }
        let oldest = self
            .store
            .lock()
            .ok()
            .and_then(|s| s.oldest(&folder).ok())
            .unwrap_or(0);
        let store = self.store.clone();
        let Some(h) = self.handle.clone() else {
            return;
        };
        self.fetching_older = true;
        let asked = folder.clone();
        let days = self.older_days(&folder);
        // the first fill of a empty folder is no time window, it does not count as a step
        let windowed = oldest > 0;
        let task = self.rt.spawn(async move {
            mail::fetch_older_days(&h, &store, &folder, oldest, days, OLDER_CAP).await
        });
        // not through server(): that one only calls back on success, and then a failure
        // (no token yet) left the button on "Loading older mail..." for good
        cx.spawn(async move |this, cx| {
            let out = task.await;
            let _ = this.update(cx, |shell, cx| {
                shell.fetching_older = false;
                match out {
                    Ok(Ok(0)) => {
                        shell.no_older.insert(asked);
                    }
                    Ok(Ok(n)) => {
                        if windowed {
                            *shell.older_presses.entry(asked).or_default() += 1;
                        }
                        let n = u32::try_from(n).unwrap_or(u32::MAX);
                        shell.list_limit = shell.list_limit.saturating_add(n).min(store::MAX_LIST);
                        shell.reload_from_store();
                    }
                    Ok(Err(e)) => shell.notice = Some(format!("Older mail not loaded: {e:#}")),
                    Err(e) => shell.notice = Some(format!("Older mail not loaded: {e}")),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// "Sync now" on one folder: only its newest page from the server, not the whole
    /// mailbox. The status bar says how it went.
    pub(crate) fn sync_one_folder(&mut self, folder: String, cx: &mut Context<Self>) {
        if self.demo {
            self.notice = Some("Demo mode, nothing to sync".into());
            return;
        }
        let Some(h) = self.handle.clone() else {
            self.notice = Some("Sign in first".into());
            return;
        };
        let name = self
            .folders
            .iter()
            .find(|f| f.id == folder)
            .map_or_else(|| "the folder".to_owned(), |f| f.name.clone());
        self.notice = Some(format!("Syncing {name}..."));
        let store = self.store.clone();
        let asked = folder.clone();
        let task = self
            .rt
            .spawn(async move { mail::fetch_older(&h, &store, &folder, 0, store::MAX_PAGE).await });
        cx.spawn(async move |this, cx| {
            let out = task.await;
            let _ = this.update(cx, |shell, cx| {
                shell.notice = Some(match out {
                    Ok(Ok(n)) => format!("{name} synced, newest {n} mails checked"),
                    Ok(Err(e)) => format!("{name} not synced: {e:#}"),
                    Err(e) => format!("{name} not synced: {e}"),
                });
                shell.reload_from_store();
                // imap and pop: Focused/Other and the local rules on what came new
                if shell.inbox_id.as_deref() == Some(asked.as_str()) {
                    let open = shell.active_id.clone();
                    shell.after_local_sync(&open, cx);
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// The caches of every account, for the names of bare addresses in a mail window.
    pub(crate) fn name_stores(&self) -> Vec<Arc<Mutex<Store>>> {
        std::iter::once(self.store.clone())
            .chain(self.others.iter().map(|o| o.store.clone()))
            .collect()
    }

    /// The newest page of one folder of the open account, no status line: for after a
    /// export, the status bar has the result of that one.
    pub(crate) fn refresh_folder_quietly(&mut self, folder: String, cx: &mut Context<Self>) {
        let Some(h) = self.handle.clone() else { return };
        let store = self.store.clone();
        let task = self
            .rt
            .spawn(async move { mail::fetch_older(&h, &store, &folder, 0, store::MAX_PAGE).await });
        cx.spawn(async move |this, cx| {
            let out = task.await;
            let _ = this.update(cx, |shell, cx| {
                match out {
                    Ok(Ok(_)) => shell.reload_from_store(),
                    Ok(Err(e)) => tracing::warn!("folder after export: {e:#}"),
                    Err(e) => tracing::warn!("folder after export crashed: {e}"),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// After a send: Sent Items of that account fetched again, quietly, so the mail is
    /// there when you look. The server puts its copy there a moment later, so it waits a
    /// bit first and looks once more after that. Only the open account has its cache here.
    pub(crate) fn refresh_sent_items(&mut self, account: &str, cx: &mut Context<Self>) {
        if self.demo || account != self.active_id {
            return;
        }
        let Some(h) = self.handle.clone() else { return };
        // rank 2 is Sent Items, see the well known folders of the sync
        let Some(sent) = self
            .store
            .lock()
            .ok()
            .and_then(|s| s.folder_by_rank(2).ok().flatten())
        else {
            return;
        };
        let store = self.store.clone();
        let task = self.rt.spawn(async move {
            let mut got = Ok(0);
            for wait in [3u64, 10] {
                tokio::time::sleep(std::time::Duration::from_secs(wait)).await;
                got = mail::fetch_older(&h, &store, &sent, 0, 25).await;
            }
            got
        });
        cx.spawn(async move |this, cx| {
            let out = task.await;
            let _ = this.update(cx, |shell, cx| {
                match out {
                    Ok(Ok(_)) => shell.reload_from_store(),
                    Ok(Err(e)) => tracing::warn!("sent items after send: {e:#}"),
                    Err(e) => tracing::warn!("sent items after send crashed: {e}"),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// A folder that shows only a few mails (focused inbox, long threads) gets older
    /// mail once, so the list is not near empty.
    pub(crate) fn fill_short_list(&mut self, cx: &mut Context<Self>) {
        const ENOUGH: usize = 25;
        // a folder was opened: its newest mails get drawn ahead
        self.predraw_recent(cx);
        let Some(folder) = self.selected_folder.clone() else {
            return;
        };
        if self.search_results.is_some() || self.messages.len() >= ENOUGH || self.fetching_older {
            return;
        }
        // an empty folder always asks the server, also when an earlier try failed
        // (the session was not ready yet); a short list only once per session
        let first_time = self.filled.insert(folder);
        if self.messages.is_empty() || first_time {
            self.fetch_older(cx);
        }
    }

    pub fn discard_draft(&mut self, id: i64) {
        if let Ok(mut s) = self.store.lock()
            && let Err(e) = s.discard_draft(id)
        {
            self.notice = Some(format!("Could not discard draft: {e}"));
        }
        self.reload_from_store();
    }

    /// Apply a change, save it and push side effects (mcp policy, server on/off).
    pub fn update_settings(&mut self, change: impl FnOnce(&mut Settings), cx: &mut Context<Self>) {
        let before = self.settings.clone();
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
        if !self.demo
            && let Err(e) = settings::save(&self.paths.settings, &self.settings)
        {
            self.notice = Some(format!("Settings not saved: {e}"));
        }
        if !self.demo && before.lock != self.settings.lock {
            crate::lock_guard::store(&self.paths.settings, &self.settings.lock);
        }
        if before.shortcuts != self.settings.shortcuts {
            crate::keymap::apply(&self.settings.shortcuts, cx);
        }
        if before.developer != self.settings.developer {
            crate::devlog::set_level(self.settings.developer.level());
            crate::devlog::set_file(self.settings.developer.log_to_file, &self.log_dir());
        }
        if before.appearance != self.settings.appearance {
            crate::theme::apply(&self.settings.appearance, self.system_appearance, cx);
        }
        *self.policy.write().unwrap_or_else(|e| e.into_inner()) = policy_from(&self.settings);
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

    pub fn start_session(&mut self, cx: &mut Context<Self>) {
        self.start_session_with(false, cx);
    }

    /// The session of the open account again, its browser window in view for the
    /// sign-in (the Sign in button of the banner: the old window was closed or hidden).
    pub(crate) fn start_session_in_view(&mut self, cx: &mut Context<Self>) {
        self.start_session_with(true, cx);
    }

    fn start_session_with(&mut self, in_view: bool, cx: &mut Context<Self>) {
        // the render browser starts with the first opened mail, not here
        if self.demo {
            self.notice = Some("Demo mode, there is no account to sign in to".into());
            return;
        }
        // a shared mailbox has no sign-in of its own: it uses its owner's session
        if matches!(
            self.kind_of(&self.active_id),
            settings::AccountKind::Shared { .. }
        ) {
            self.bind_shared_all();
            self.notice = Some("A shared mailbox uses the session of its account".into());
            cx.notify();
            return;
        }
        // imap and pop log in to their own server, not trough the microsoft browser.
        // "Sign in" in the status bar opened a microsoft login for them and the
        // account never came back
        if self.kind_of(&self.active_id).is_mail_server() {
            let id = self.active_id.clone();
            self.notice = Some("Connecting to the mail server again".into());
            self.reconnect_account(&id, cx);
            cx.notify();
            return;
        }
        self.stop_session();
        let cfg = SessionConfig {
            start_url: None,
            browser: self.settings.general.browser.clone(),
            profile_dir: self.paths.profile.clone(),
            headless: self.settings.general.headless && !in_view,
            // the first account remembers its address in the settings, another one has it
            account_hint: if self.active_id == crate::accounts::PRIMARY {
                self.settings.general.account.clone()
            } else {
                self.account.as_ref().map(|a| a.1.clone())
            },
            // the name for the bar in a sign-in window
            account_name: self
                .custom_label(&self.active_id)
                .or_else(|| self.account.as_ref().map(|a| a.0.clone()))
                .filter(|n| !n.is_empty()),
            sign_in_window: in_view,
            label: self.active_id.clone(),
            gateway: crate::gateway::target_for(
                &self.settings.general,
                &self.active_id,
                &self.account_name(&self.active_id),
            ),
        };
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let tokens = self.tokens.clone();
        let (handle, commands) = session::handle();
        self.handle = Some(handle);
        self.auto_synced = false;
        self.session_task = Some(self.rt.spawn(async move {
            if let Err(e) = session::run(cfg, tokens, tx, commands).await {
                tracing::error!("session ended: {e:#}");
            }
        }));
        // tokio channels do not need the tokio runtime to receive, so gpui can await it directly
        // events go by account: after a switch this session can be a background one
        let id = self.active_id.clone();
        self.pump = Some(cx.spawn(async move |this, cx| {
            while let Some(ev) = rx.recv().await {
                let alive = this.update(cx, |shell, cx| {
                    shell.account_event(&id, ev, cx);
                    cx.notify();
                });
                if alive.is_err() {
                    break;
                }
            }
        }));
    }

    pub fn stop_session(&mut self) {
        if let Some(t) = self.session_task.take() {
            t.abort();
        }
        self.pump = None;
        self.handle = None;
        self.tokens.clear();
        self.session = SessionState::Idle;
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

    /// Pick a picture, cut it to a wide strip and keep a copy next to the cache.
    pub fn choose_header_image(&mut self, cx: &mut Context<Self>) {
        let paths = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Use as background".into()),
        });
        let target = self
            .paths
            .database
            .parent()
            .map(|d| d.join("header.png"))
            .unwrap_or_default();
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = paths.await else {
                return;
            };
            let Some(src) = paths.into_iter().next() else {
                return;
            };
            let made = cx
                .background_executor()
                .spawn({
                    let target = target.clone();
                    async move { make_header_strip(&src, &target) }
                })
                .await;
            let _ = this.update(cx, |s, cx| match made {
                Ok(()) => {
                    s.update_settings(|st| st.appearance.header_image = Some(target), cx);
                    s.header_image = settings_header_image(&s.settings);
                    cx.notify();
                }
                Err(e) => {
                    s.notice = Some(format!("That picture can not be used: {e}"));
                    cx.notify();
                }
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

    /// Sign out asks first: it forgets the browser profile and signing in again
    /// often needs the second factor. The dialog comes up on the next notify.
    pub fn sign_out(&mut self) {
        self.sign_out_asked = true;
    }

    /// the confirm of sign out, the yes button does the real work
    fn ask_sign_out(&mut self, cx: &mut Context<Self>) {
        self.ask(
            "Sign out?",
            "This forgets the sign-in of this computer. Signing in again can ask \
             for your password and a second factor (code or app).",
            "Sign out",
            true,
            |s, cx| {
                s.sign_out_now();
                cx.notify();
            },
            cx,
        );
    }

    /// Forget the browser profile too, next start asks to sign in again.
    fn sign_out_now(&mut self) {
        self.stop_session();
        if self.paths.profile.exists()
            && let Err(e) = std::fs::remove_dir_all(&self.paths.profile)
        {
            self.notice = Some(format!("Could not remove browser profile: {e}"));
        }
        self.endpoints.clear();
    }

    pub(crate) fn on_session_event_pub(&mut self, ev: SessionEvent, cx: &mut Context<Self>) {
        self.on_session_event(ev, cx);
    }

    fn on_session_event(&mut self, ev: SessionEvent, cx: &mut Context<Self>) {
        match ev {
            SessionEvent::State(s) => {
                let ready = matches!(s, SessionState::Ready { .. });
                self.session = s;
                if ready {
                    self.sign_in_hidden.remove(&self.active_id);
                }
                self.repair_shared_owners(cx);
                self.bind_shared_all();
                // the calendar said "not signed in": now it can load
                if ready {
                    let id = self.active_id.clone();
                    self.flush_outbox_for(&id, cx);
                    self.replay_pending(&id, cx);
                    self.upload_local_drafts_for(&id, cx);
                }
                if ready && self.view == View::Calendar && self.cal.error.is_some() {
                    self.load_calendar(false, cx);
                }
                if ready && self.account.is_none() {
                    self.server(
                        "Reading the account",
                        |h| async move { mail::me(&h).await },
                        |shell, who, cx| {
                            let addr = who.1.trim().to_ascii_lowercase();
                            if shell.active_id == crate::accounts::PRIMARY
                                && mail::bare_address(&addr).is_some()
                                && shell.settings.general.account.as_deref() != Some(addr.as_str())
                            {
                                shell.update_settings(|s| s.general.account = Some(addr), cx);
                            }
                            shell.account = Some(who);
                            shell.load_account_photo(cx);
                        },
                        cx,
                    );
                }
                if ready && !self.auto_synced {
                    self.auto_synced = true;
                    self.start_sync(crate::sync::AUTO_SYNC_DELAY, cx);
                    self.start_sync_timer(cx);
                    self.prefetch_pages(cx);
                }
            }
            SessionEvent::Endpoint(ep) => {
                if self.endpoints.len() < MAX_ENDPOINTS {
                    self.endpoints.insert(ep);
                }
            }
        }
    }

    /// The file of the named tokens, next to the one token of before.
    fn mcp_tokens_path(&self) -> PathBuf {
        self.paths.mcp_token.with_file_name("mcp-tokens.json")
    }

    /// The mailboxes for the mcp server: the open account and the others, each with
    /// its own cache. Called after every change of accounts.
    pub(crate) fn refresh_mcp_accounts(&self) {
        let mut list = vec![mcp::McpAccount {
            id: self.active_id.clone(),
            label: self
                .account
                .as_ref()
                .map(|a| a.1.clone())
                .unwrap_or_else(|| self.active_id.clone()),
            store: self.store.clone(),
        }];
        // the unused first account is an empty mailbox, agents should not see it
        list.extend(self.others.iter().filter(|o| !self.hidden_account(&o.id)).map(|o| mcp::McpAccount {
            id: o.id.clone(),
            label: o.label(),
            store: o.store.clone(),
        }));
        *self.mcp_accounts.write().unwrap_or_else(|e| e.into_inner()) = list;
        self.publish_link();
    }

    fn sync_token_set(&self) {
        *self
            .mcp_token_set
            .write()
            .unwrap_or_else(|e| e.into_inner()) =
            self.mcp_tokens.iter().map(|t| t.token.clone()).collect();
    }

    fn start_mcp(&mut self, cx: &mut Context<Self>) {
        match mcp::load_tokens(&self.mcp_tokens_path(), &self.paths.mcp_token) {
            Ok(list) => self.mcp_tokens = list,
            Err(e) => {
                self.notice = Some(format!("MCP tokens: {e:#}"));
                return;
            }
        }
        // the first time: one token, so the copy button works at once
        if self.mcp_tokens.is_empty() {
            self.add_mcp_token("Default".into());
        }
        self.sync_token_set();
        self.refresh_mcp_accounts();
        let (port, tokens, accounts, policy) = (
            self.settings.mcp.port,
            self.mcp_token_set.clone(),
            self.mcp_accounts.clone(),
            self.policy.clone(),
        );
        let task = self
            .rt
            .spawn(async move { mcp::serve(port, tokens, accounts, policy, Some(mcp_pictures())).await });
        cx.spawn(async move |this, cx| {
            let result = task.await.map_err(anyhow::Error::from).and_then(|r| r);
            let _ = this.update(cx, |shell, cx| {
                match result {
                    Ok(handle) if shell.settings.mcp.enabled => shell.mcp = Some(handle),
                    Ok(_) => {}
                    Err(e) => {
                        shell.notice = Some(format!(
                            "MCP server: {e:#}. Is the port in use? Pick another in Settings > MCP"
                        ))
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// A new token with a name; the server takes it at once.
    pub fn add_mcp_token(&mut self, name: String) -> Option<mcp::AccessToken> {
        if self.mcp_tokens.len() >= 50 {
            self.notice = Some("That is a lot of tokens, delete some first".into());
            return None;
        }
        let token = mcp::AccessToken::generate();
        self.mcp_tokens.push(mcp::NamedToken {
            name: mcp::clean_name(&name),
            created: chrono::Utc::now().timestamp(),
            token: token.clone(),
        });
        if let Err(e) = mcp::save_tokens(&self.mcp_tokens_path(), &self.mcp_tokens) {
            self.notice = Some(format!("MCP token not saved: {e:#}"));
        }
        self.sync_token_set();
        Some(token)
    }

    /// Delete a token: agents that use it get refused from now on.
    pub fn delete_mcp_token(&mut self, name: &str, created: i64, cx: &mut Context<Self>) {
        // by name and time, not by place: the list can change while the question is open
        let Some(index) = self
            .mcp_tokens
            .iter()
            .position(|t| t.name == name && t.created == created)
        else {
            return;
        };
        let gone = self.mcp_tokens.remove(index);
        if let Err(e) = mcp::save_tokens(&self.mcp_tokens_path(), &self.mcp_tokens) {
            self.notice = Some(format!("MCP token list not saved: {e:#}"));
        }
        self.sync_token_set();
        self.notice = Some(format!("Token \"{}\" deleted", gone.name));
        cx.notify();
    }

    /// A new port for the server: checked, saved, and the server moves to it.
    pub fn set_mcp_port(&mut self, port: Option<u16>, cx: &mut Context<Self>) {
        let Some(port) = port.filter(|p| *p >= 1024) else {
            self.notice = Some("A port is a number from 1024 to 65535".into());
            cx.notify();
            return;
        };
        self.update_settings(move |s| s.mcp.port = port, cx);
        self.restart_mcp(cx);
        self.notice = Some(format!(
            "MCP is on port {port} now: give your agents the new address"
        ));
    }

    /// The server again on an other port (the setting changed).
    pub fn restart_mcp(&mut self, cx: &mut Context<Self>) {
        self.mcp = None;
        if self.settings.mcp.enabled {
            self.start_mcp(cx);
        }
        cx.notify();
    }
}

fn policy_from(s: &Settings) -> Policy {
    Policy::new(
        s.mcp
            .allowed
            .iter()
            .map(|a| (a.account.clone(), a.folders.clone())),
        s.mcp.allow_draft_proposals,
    )
}

/// The top bar picture of the settings, None when there is none or it can not be read.
pub(crate) fn settings_header_image(s: &Settings) -> Option<std::sync::Arc<gpui::Image>> {
    let path = s.appearance.header_image.as_ref()?;
    // only the strip the app made itself, small and a png
    let meta = std::fs::metadata(path).ok()?;
    if !meta.is_file() || meta.len() > MAX_STRIP_FILE {
        return None;
    }
    let bytes = std::fs::read(path).ok()?;
    if mail::attachments::image_type(&bytes) != Some("image/png") {
        return None;
    }
    Some(std::sync::Arc::new(gpui::Image::from_bytes(
        gpui::ImageFormat::Png,
        bytes,
    )))
}

/// the picture file the user picks, at most this big
const MAX_PICTURE_FILE: u64 = 10 * 1024 * 1024;
/// width and height of a picked picture, at most
const MAX_PICTURE_SIDE: u32 = 8000;
/// the strip the app keeps, it is small: a bigger file there was not made by us
const MAX_STRIP_FILE: u64 = 2 * 1024 * 1024;

/// What kind of picture the first bytes say, only the ones we decode.
fn picture_format(head: &[u8]) -> Option<image::ImageFormat> {
    match mail::attachments::image_type(head)? {
        "image/png" => Some(image::ImageFormat::Png),
        "image/jpeg" => Some(image::ImageFormat::Jpeg),
        "image/gif" => Some(image::ImageFormat::Gif),
        _ => None,
    }
}

/// A wide strip from the middle of a picture, 1920 wide, as png. The file is checked
/// first: a plain file, not too big, a real png, jpeg or gif by its bytes (not its
/// name), and not too many pixels, before the whole picture is decoded.
fn make_header_strip(src: &std::path::Path, target: &std::path::Path) -> anyhow::Result<()> {
    const W: u32 = 1920;
    const H: u32 = 120;
    let img = decode_checked_picture(src)?;
    let scaled = img.resize_to_fill(W, H, image::imageops::FilterType::Lanczos3);
    if let Some(dir) = target.parent() {
        std::fs::create_dir_all(dir)?;
    }
    scaled.save_with_format(target, image::ImageFormat::Png)?;
    Ok(())
}

/// A picture from outside (the user, a theme), decoded with care: a plain file (no
/// link), not too big, a real png, jpeg or gif by its bytes (not its name), and not too
/// many pixels, before the whole picture is decoded. The caller saves it again as a
/// new png, only that one is ever shown.
pub(crate) fn decode_checked_picture(src: &std::path::Path) -> anyhow::Result<image::DynamicImage> {
    decode_with_limits(src, MAX_PICTURE_SIDE, 256 * 1024 * 1024)
}

/// A theme picture comes from a stranger and is made small anyway: a lower roof, so a
/// gallery full of big pictures can not push the laptop into swap (4000 px is 64 MB
/// of pixels at most)
pub(crate) fn decode_theme_picture(src: &std::path::Path) -> anyhow::Result<image::DynamicImage> {
    decode_with_limits(src, 4000, 96 * 1024 * 1024)
}

fn decode_with_limits(
    src: &std::path::Path,
    side: u32,
    alloc: u64,
) -> anyhow::Result<image::DynamicImage> {
    use std::io::Read as _;
    let meta = std::fs::symlink_metadata(src)?;
    if !meta.is_file() {
        anyhow::bail!("that is no normal file");
    }
    if meta.len() > MAX_PICTURE_FILE {
        anyhow::bail!("the file is bigger than 10 MB");
    }
    let mut head = [0u8; 16];
    let n = std::fs::File::open(src)?.read(&mut head)?;
    let format = picture_format(&head[..n])
        .ok_or_else(|| anyhow::anyhow!("only PNG, JPEG or GIF pictures can be used"))?;
    let mut reader = image::ImageReader::open(src)?;
    reader.set_format(format);
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(side);
    limits.max_image_height = Some(side);
    limits.max_alloc = Some(alloc);
    reader.limits(limits);
    reader
        .decode()
        .map_err(|e| anyhow::anyhow!("the picture can not be read ({e})"))
}

#[cfg(test)]
mod picture_tests {
    use super::*;

    #[test]
    fn only_real_pictures_and_not_too_big() {
        let dir = tempfile::tempdir().unwrap();
        let out = dir.path().join("strip.png");
        // a text file named .png is refused by its bytes
        let fake = dir.path().join("fake.png");
        std::fs::write(&fake, b"<svg onload=x>").unwrap();
        assert!(make_header_strip(&fake, &out).is_err());
        // a folder is no picture
        assert!(make_header_strip(dir.path(), &out).is_err());
        // a real small png works and gives the strip
        let ok = dir.path().join("ok.png");
        image::RgbaImage::new(40, 30).save(&ok).unwrap();
        make_header_strip(&ok, &out).unwrap();
        let strip = image::open(&out).unwrap();
        assert_eq!((strip.width(), strip.height()), (1920, 120));
        // too many pixels is refused before it is decoded
        let huge = dir.path().join("huge.png");
        image::GrayImage::new(9000, 2).save(&huge).unwrap();
        assert!(make_header_strip(&huge, &out).is_err());
    }
}
