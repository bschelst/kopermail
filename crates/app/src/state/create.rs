// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Make the state of the main window at the start.

use lang::tr;
use super::*;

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
                .placeholder(tr!("Search"))
                // esc empties the box, that leaves the search like in outlook
                .clean_on_escape()
        });
        let account_menu_search =
            cx.new(|cx| InputState::new(window, cx).placeholder(tr!("Search an account")));
        let folder_filter = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(tr!("Filter folders"))
                .clean_on_escape()
        });
        // each letter filters the tree at once
        cx.observe(&folder_filter, |_, _, cx| cx.notify()).detach();
        cx.observe_window_activation(window, |this: &mut Self, window, cx| {
            let software = window.gpu_specs().is_some_and(|g| g.is_software_emulated);
            this.logo_glow = this.logo_glow.after(window.is_window_active(), software);
            if window.is_window_active() {
                this.wake_session();
                this.warm_renderer_soon();
            }
            cx.notify();
        })
        .detach();
        let storage_filter = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(tr!("Filter folders"))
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
        let language_select = crate::settings::language_select(window, cx);
        let addon_filter = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(tr!("Search add-ons"))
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
        let on_quit = cx.on_app_quit(|this: &mut Self, cx| {
            // the window can be gone already (in the tray), then it was kept at its close
            let _ = this.main_window.update(cx, |_, window, cx| crate::window_place::closing(window, cx));
            // first, a slow send after this may not cost what is typed
            this.keep_open_composes(cx);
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
        let on_release = cx.on_release(|this: &mut Self, cx| {
            this.keep_open_composes(cx);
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
        // the file like it is at the start, a change outside the app is seen at the next save
        let settings_seen = ::settings::on_disk::fingerprint(&paths.settings);
        let removing_first =
            !demo && crate::accounts::remove_first::removal_open(&paths.database);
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
            groups_note: None,
            senders_note: None,
            copies_note: None,
            quotes_note: None,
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
            split_w: std::rc::Rc::new(std::cell::Cell::new(1000.)),
            mail_x: gpui::ScrollHandle::new(),
            mail_x_key: std::cell::RefCell::new(None),
            mail_x_bar: std::cell::Cell::new((gpui::Pixels::ZERO, None)),
            sign_in_clicked: Default::default(),
            sign_in_hidden: Default::default(),
            account_gen: 0,
            messages: Vec::new(),
            twins: Default::default(),
            selected_message: None,
            body: None,
            body_loading: false,
            search,
            account_menu_search,
            folder_filter,
            storage_filter,
            addon_filter,
            language_select,
            folder_filter_open: false,
            hints_lang: "",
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
            pick_end: None,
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
            speech_get: None,
            dict_search: None,
            mail_note: None,
            note_mails: Default::default(),
            note_turn: 0,
            mailto_waits: None,
            keys_on_list: false,
            key_pane: Default::default(),
            ai_focus: cx.focus_handle(),
            keys_on_thread: false,
            outbox: Vec::new(),
            sending_rows: Default::default(),
            mailbox_storage: Default::default(),
            outbox_timer: None,
            merge_run: Default::default(),
            update: Default::default(),
            pending_ops: Vec::new(),
            pending_replaying: Default::default(),
            pending_recovered: Default::default(),
            pending_timer: None,
            folder_edit: None,
            folder_edit_sub: None,
            dialog: None,
            sign_out_asked: false,
            onboarding: false,
            removing_first,
            first_life: 0,
            signing_out: Default::default(),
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
            news_owner: Default::default(),
            emls: Vec::new(),
            eml_seq: 0,
            eml_waits: None,
            eml_default: None,
            invites: Default::default(),
            propose: None,
            proposal_moving: None,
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
            new_senders: Default::default(),
            empty_why: None,
            logo_glow: crate::ui::Glow::SHORT,
            session_woken: None,
            created: std::time::Instant::now(),
            pgp_lookup_input: None,
            pgp_account: None,
            pgp_view: None,
            sealed: Default::default(),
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
            gone_hits: Default::default(),
            read_clicks: Default::default(),
            server_searching: None,
            server_outcome: None,
            server_more: None,
            server_gen: 0,
            verify_open: None,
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
            fetching_older_all: false,
            no_older: Default::default(),
            fetching_oldest: false,
            fetching_oldest_all: false,
            whole_folders: Default::default(),
            older_presses: Default::default(),
            filled: std::collections::HashSet::new(),
            refreshed: std::collections::HashMap::new(),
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
            sel_mt: None,
            settings_seen,
            settings_waiting: None,
            mt_lang_pick: None,
            speech_lang_pick: None,
            speech_lang_closed: None,
            announced: std::collections::HashSet::new(),
            main_window: window.window_handle(),
            _subscriptions: vec![subscription, on_quit, on_release, on_sign_out],
            drafts: Vec::new(),
            mcp: None,
            mcp_tokens: Vec::new(),
            mcp_revoked: Vec::new(),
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
}
