// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Make the view of a new mail with all its fields.

use lang::tr;
use super::*;

pub(super) fn input(
    window: &mut Window,
    cx: &mut Context<ComposeView>,
    ph: impl Into<SharedString>,
    value: &str,
) -> Entity<InputState> {
    let value = value.to_owned();
    cx.new(|cx| {
        let mut s = InputState::new(window, cx).placeholder(ph);
        if !value.is_empty() {
            s.set_value(value, window, cx);
        }
        s
    })
}

/// the content keys of the .eml and .ics files of a old draft, when it is opened
fn old_item_keys(files: &[mail::Attachment]) -> Vec<u64> {
    files
        .iter()
        .filter(|a| {
            let n = a.name.to_ascii_lowercase();
            n.ends_with(".eml") || n.ends_with(".ics")
        })
        .map(|a| a.content_key())
        .collect()
}

impl ComposeView {
    pub fn new(init: ComposeInit, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let fresh = init.prefill.is_none();
        let quote = match &init.original {
            Some((m, Some(b))) if fresh => Some(quote_html(m, b, init.time_fmt)),
            _ => None,
        };
        let sig_html = init.signature.as_deref().map(format::snippet_html);
        // what the template part is now, a template from the menu replaces it
        let mut applied = tpl_part::Applied {
            subject: Some(init.subject.trim().to_owned()),
            ..Default::default()
        };
        let (mut draft, dref) = init.prefill.unwrap_or_else(|| {
            // an empty line to type on (or the template), the signature, then the original mail
            let part = match (&init.template, &init.intro) {
                (Some(t), _) => t.html.clone(),
                (None, Some(intro)) => tpl_part::part_html(Some(intro), sig_html.as_deref()),
                (None, None) => tpl_part::part_html(None, sig_html.as_deref()),
            };
            let mut body = part.clone();
            let holds = init.template.as_ref().is_some_and(|t| t.holds_quote);
            if !holds && let Some(q) = &quote {
                body.push_str(q);
            }
            if init.intro.is_none() || init.template.is_some() {
                applied.part = tpl_part::flat_of(&part);
                applied.holds_quote = holds;
            }
            let d = Draft {
                subject: init.subject.clone(),
                body,
                html: init.html,
                attachments: if quote.is_some() {
                    big_original(init.original.as_ref())
                } else {
                    Vec::new()
                },
                read_receipt: init.read_receipt,
                ..Draft::default()
            };
            (d, None)
        });
        // set only on a mail back from the outbox, see the fetch at the end
        let reopen = draft.originals.take().map(|o| (o, draft.body.clone()));
        let join = |l: &[String]| l.join("; ");
        // the people become tokens, the inputs are for typing more
        // a bare address gets the name we know from earlier mail, like outlook does
        let (to_n, cc_n, bcc_n) = (
            recips::with_names(&draft.to, &init.name_stores),
            recips::with_names(&draft.cc, &init.name_stores),
            recips::with_names(&draft.bcc, &init.name_stores),
        );
        let mut recips = recips::Recipients::from_lists(&to_n, &cc_n, &bcc_n);
        let (auto_cc, auto_bcc) = &init.auto_copies;
        let auto_keys = if init.auto_add {
            auto_copies::add_copies(&mut recips, auto_cc, auto_bcc)
        } else {
            // in a reply a Cc can be somebody of the original too, that one stays
            let reply = draft.own_quote || draft.body.contains(tpl_part::QUOTE_LINE);
            auto_copies::there_already(&recips, if reply { &[] } else { auto_cc }, auto_bcc)
        };
        let recips_bcc_empty = recips.bcc.is_empty();
        let to = input(window, cx, "", "");
        let cc = input(window, cx, "", "");
        let bcc = input(window, cx, "", "");
        let reply_to = input(window, cx, tr!("Replies go to"), &join(&draft.reply_to));
        let subject = input(window, cx, tr!("Add a subject"), &draft.subject);
        let example = SharedString::from(crate::mailbox_ui::tomorrow_example());
        let schedule = input(window, cx, example.clone(), "");
        let remind_input = input(window, cx, example, "");
        let link_url = input(
            window,
            cx,
            tr!("https://... (OneDrive or SharePoint share link)"),
            "",
        );
        let link_name = input(window, cx, tr!("Name (optional)"), "");
        let hyperlink = input(window, cx, tr!("https://... or name@example.com"), "");
        let table_rows = input(window, cx, tr!("Rows"), "3");
        let table_cols = input(window, cx, tr!("Columns"), "3");
        let emoji_search = input(window, cx, tr!("Search emoji (english name)"), "");
        let book_search = input(window, cx, tr!("Search people"), "");
        // web pictures of the quote: a content id now, the files come in the background
        let web_plan = match &init.original {
            Some((_, Some(b))) if fresh && draft.html && init.web_pictures => b
                .html
                .as_deref()
                // the trackers the reader left out are not asked by the quote either
                .map(|h| if init.no_trackers { mail::trackers::strip(h).0 } else { h.to_owned() })
                .map(|h| quote_web::plan(&h, chrono::Utc::now().timestamp_millis()))
                .unwrap_or_default(),
            _ => Vec::new(),
        };
        // the body: html goes into the editor as it is, plain text line by line
        let t = std::time::Instant::now();
        let doc = if draft.html {
            richtext::from_html_with(&draft.body, &quote_web::ids(&web_plan))
        } else {
            richtext::Doc::from_text(&draft.body)
        };
        tracing::info!(
            "compose body read in {} ms ({} bytes)",
            t.elapsed().as_millis(),
            draft.body.len()
        );
        // an imported outlook signature shows as its drawn picture
        if draft.html {
            sig_exact::adopt_body(&draft.body, &mut draft.attachments, &init.signatures);
        }
        let pictures = pictures_of(&draft.attachments);
        // opened again from before the copy keys were kept: the .eml and .ics it has now
        // may be the server copy, else they go a second time. Only these, a file added
        // later is a own file and goes up
        if draft.is_old_row() {
            draft.item_copies.extend(old_item_keys(&draft.attachments));
        }
        // the same for the other files: what it has now can be the server copy, a file
        // added later is a own one, also with the same name and size
        let now: Vec<u64> = draft.attachments.iter().map(mail::Attachment::content_key).collect();
        draft.file_copies.get_or_insert(now);
        draft.item_keys_old = false;
        draft.item_keys_kept_test = false;
        let editor = cx.new(|cx| {
            let mut e = crate::editor::RichEditor::new(cx);
            e.paste_pictures = true;
            e.emoticons = init.emoticons;
            for (cid, pic) in pictures {
                e.add_picture(&cid, pic);
            }
            e.set_doc(doc, cx);
            e
        });
        // a forward has no one in To yet: the cursor goes there first, like outlook
        if matches!(init.kind, ComposeKind::New | ComposeKind::Forward(_)) && draft.to.is_empty() {
            to.update(cx, |s, cx| s.focus(window, cx));
        } else {
            let focus = editor.read(cx).focus.clone();
            window.focus(&focus, cx);
        }
        let mut subs = Vec::new();
        for (field, state) in [
            (AddressField::To, &to),
            (AddressField::Cc, &cc),
            (AddressField::Bcc, &bcc),
        ] {
            subs.push(cx.subscribe_in(
                state,
                window,
                move |this, st, ev: &InputEvent, window, cx| match ev {
                    InputEvent::Change => {
                        let text = st.read(cx).value().to_string();
                        // a ; or a pasted list: the finished part turns into tokens
                        let text = this.take_finished(field, &text, window, cx);
                        this.tok_sel = None;
                        if field == AddressField::To {
                            this.follow_spell_memory(cx);
                        }
                        this.suggest(field, &text, window, cx);
                        this.recipients_changed(cx);
                        cx.notify();
                    }
                    InputEvent::PressEnter { .. } => {
                        this.enter_in_field(field, window, cx);
                    }
                    InputEvent::Blur => {
                        this._lookup = None;
                        this.suggestions.clear();
                        cx.notify();
                    }
                    // the line in the theme color moves to this field
                    InputEvent::Focus => cx.notify(),
                },
            ));
        }
        // these two only for the line under the field you are in
        for state in [&subject, &reply_to] {
            subs.push(cx.subscribe(state, |_, _, ev: &InputEvent, cx| {
                if matches!(ev, InputEvent::Focus | InputEvent::Blur) {
                    cx.notify();
                }
            }));
        }
        // a picture clicked in the text: the picture bar comes up
        subs.push(
            cx.subscribe(&editor, |_, _, _: &crate::editor::PictureSelection, cx| {
                cx.notify()
            }),
        );
        // a picture pasted in the text becomes an inline attachment
        subs.push(
            cx.subscribe(&editor, |this, _, ev: &crate::editor::PastedPicture, cx| {
                this.paste_picture(&ev.0, cx)
            }),
        );
        // pictures in a pasted copy (out of a other mail): their files go along
        subs.push(
            cx.subscribe(&editor, |this, _, ev: &crate::editor::PastedFiles, cx| {
                this.paste_files(ev.0.clone(), cx)
            }),
        );
        // ctrl+click on a link in the text: open it, same checks as a link in a mail
        subs.push(
            cx.subscribe(&editor, |this, _, ev: &crate::editor::OpenLink, cx| {
                let (url, account) = (ev.0.clone(), this.account.clone());
                let _ = this.shell.update(cx, |s, cx| {
                    // a mail address: a new mail here, not an other mail program
                    let url = url.trim_start();
                    if url.get(..7).is_some_and(|h| h.eq_ignore_ascii_case("mailto:")) {
                        s.open_mailto(url, cx)
                    } else {
                        s.open_link_of(url, &account, cx)
                    }
                });
            }),
        );
        // the person card state of this compose (recip_field.rs hover_place) goes with it
        let card_place = format!("c:{}", cx.entity_id());
        cx.on_release(move |_, _| crate::hover_card::forget(&card_place)).detach();
        // a typed {{ word: the list of variables follows it
        subs.push(cx.observe(&editor, |this, _, cx| {
            this.follow_vars(cx);
            // an @ at a word start: the people list
            this.follow_mention(cx);
            // a signature from outlook that came in (template, other From): its picture
            this.adopt_signatures(cx);
        }));
        // "Language: ..." in the right click menu of a word
        subs.push(cx.subscribe(
            &editor,
            |this, _, ev: &crate::editor::SpellLangPicked, cx| {
                this.pick_spell_lang(ev.0.clone(), cx)
            },
        ));
        subs.push(
            cx.subscribe(&editor, |this, _, ev: &crate::editor::PopupKey, cx| {
                if !this.mention_key(ev.0, cx) {
                    crate::tvars::ui::auto_key(this, ev.0, cx);
                }
            }),
        );
        subs.push(Self::watch_book_search(&book_search, window, cx));
        // the picker list follows the search line
        subs.push(cx.subscribe(&emoji_search, |_, _, ev: &InputEvent, cx| {
            if matches!(ev, InputEvent::Change) {
                cx.notify();
            }
        }));
        let border_picker = picture_bar::border_picker(&mut subs, window, cx);
        let editing = dref.is_some();
        let saved_print = editing.then(|| fingerprint(&draft));
        let from_label = init.me.clone();
        // a saved mail keeps its From, a reply starts from the address the mail came to
        let picked_from =
            from_part::known_sender(&init.senders, draft.from.as_deref()).or_else(|| {
                let body = init.original.as_ref().and_then(|(_, b)| b.as_ref());
                body.filter(|_| !matches!(init.kind, ComposeKind::New))
                    .and_then(|b| from_part::sender_for_reply(&init.senders, &b.to, &b.cc))
            });
        // a reply opened again before the server answered: who is taken off now stays off too
        let reply_put: Vec<String> = if draft.exact_recipients || matches!(init.kind, ComposeKind::New) {
            Vec::new()
        } else {
            draft.to.iter().chain(&draft.cc).map(|r| recips::key_of(r)).collect()
        };
        let reply_sender = cached_recipients(init.original.as_ref(), &init.kind, &init.me)
            .0
            .first()
            .map(|r| recips::key_of(r));
        let sigs_put = fresh.then(|| match &init.template {
            Some(t) => t.signature.clone().into_iter().collect(),
            None => init.signature.clone().into_iter().collect(),
        });
        let mut view = Self {
            embedded: init.embedded,
            // what was chosen for a mail that opens again (undo send, a local draft, a error
            // with the key) goes before the default of the account
            pgp: draft.pgp.or(init.pgp_default.filter(|_| draft.smime.is_none())),
            // both on by default: PGP wins, as before there was S/MIME
            smime: draft
                .smime
                .or(init.smime_default.filter(|_| init.pgp_default.is_none() && draft.pgp.is_none())),
            smime_book: init.smime_book.clone(),
            smime_warn: None,
            from_label,
            senders: init.senders.clone(),
            from: picked_from,
            auto_keys,
            draw: draw::DrawState::opened(
                // the demo can show the Draw tab without a click
                init.demo && std::env::args().any(|a| a == "--demo-open=compose-draw"),
            ),
            kind: init.kind,
            home: None,
            own_quote: draft.own_quote || (fresh && matches!(init.original, Some((_, Some(_))))),
            exact_recipients: draft.exact_recipients,
            reply_put,
            reply_sender,
            recipients_off: draft.recipients_off.clone(),
            to,
            cc,
            bcc,
            recips,
            tok_sel: None,
            card: None,
            mention: None,
            hours: Default::default(),
            reply_to,
            subject,
            editor,
            hyperlink,
            show_hyperlink: false,
            table_rows,
            table_cols,
            show_table_form: false,
            table_hover: std::rc::Rc::default(),
            schedule,
            show_bcc: !recips_bcc_empty,
            send_warn: None,
            merge: Default::default(),
            tab: if init.demo && std::env::args().any(|a| a == "--demo-open=compose-draw") {
                ribbon::Tab::Draw
            } else if init.demo && std::env::args().any(|a| a == "--demo-open=compose-table") {
                ribbon::Tab::Insert
            } else {
                ribbon::Tab::Message
            },
            show_reply_to: !draft.reply_to.is_empty(),
            show_schedule_input: false,
            importance: draft.importance,
            sensitivity: draft.sensitivity,
            read_receipt: draft.read_receipt,
            delivery_receipt: draft.delivery_receipt,
            html: draft.html,
            categories: draft.categories.clone(),
            all_categories: init.categories,
            send_at: draft.send_at,
            remind: remind_part::Remind::new(draft.remind_at, remind_input),
            attachments: draft.attachments,
            links: draft.links,
            link_url,
            link_name,
            show_link_input: false,
            preview: None,
            preview_size: (0., 0.),
            preview_on: false,
            renderer: init.renderer,
            browser: init.browser,
            scale: window.scale_factor(),
            dref,
            error: None,
            status: None,
            busy: false,
            discard_armed: false,
            discard_after_save: false,
            close_after_save: false,
            sending: false,
            saving: false,
            baked: None,
            send_gen: 0,
            emoji_search,
            book: super::book_picker::BookPicker::new(book_search),
            focus_memo: Default::default(),
            uploads: Default::default(),
            page: Default::default(),
            find: Default::default(),
            emoji_group: emojis::Group::SmileysAndEmotion,
            emoji_lines: None,
            emoji_scroll: gpui::UniformListScrollHandle::new(),
            emoji_warm: 0,
            emoji_recent: init.emoji_recent.clone(),
            saved_print,
            suggestions: Vec::new(),
            suggest_for: None,
            _lookup: None,
            signatures: init.signatures,
            templates: init.templates,
            store: init.store,
            handle: init.handle,
            originals_need: None,
            originals_to_outbox: false,
            originals_body: None,
            // a mail opened again (local draft, back from the outbox) still asks
            originals_missing: draft.missing_files.iter().map(orig_plan::Missing::from_note).collect(),
            missing_ask: false,
            missing_ok: false,
            maybe_sent: draft.maybe_sent.clone(),
            item_copies: draft.item_copies.clone(),
            file_copies: draft.file_copies.clone(),
            taken_off: draft.taken_off.clone(),
            account: init.account.clone(),
            rt: init.rt,
            demo: init.demo,
            shell: init.shell,
            ai: Default::default(),
            _subs: subs,
            border_picker,
            _autosave: None,
            vars: Default::default(),
            applied,
            quote_html: quote,
            default_sig: init.signature.clone(),
            sigs_put,
            people_coming: false,
            spell_touched: false,
            dictate: None,
            fixes: Default::default(),
            strip_scroll: Default::default(),
            local_row: init.local_row,
            leaving: draft.leaving.clone(),
            sealed_quote: draft.sealed_quote || init.sealed,
            retracting: false,
            viewers: att_open::Viewers::default(),
            name_stores: init.name_stores.clone(),
        };
        view.register_local_row(cx);
        // the shell keeps what is typed when the app quits
        let (shell, me) = (view.shell.clone(), cx.weak_entity());
        cx.defer(move |cx| {
            let _ = shell.update(cx, |s, _| {
                s.local.views.retain(|v| v.upgrade().is_some());
                s.local.views.push(me);
            });
        });
        if let Some(t) = &init.template {
            if let Some(p) = t.priority {
                view.take_priority(Some(p));
            }
            if t.cursor {
                view.editor.update(cx, |e, cx| {
                    e.take_marker(crate::tvars::CURSOR, cx);
                });
            }
        }
        view.start_autosave(window, cx);
        // a moment after the window is up: the emoji of the picker are made unseen
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(1500))
                .await;
            let _ = this.update(cx, |v, cx| {
                v.emoji_warm = 1;
                cx.notify();
            });
        })
        .detach();
        // a new reply, or one that came with text (from the AI panel) but no people yet
        // not when the lists were final before: an empty To was the choice of the user
        let no_people =
            view.recips.to.is_empty() && view.dref.is_none() && !view.exact_recipients;
        if fresh || no_people {
            let cached = cached_recipients(init.original.as_ref(), &view.kind, &init.me);
            view.fill_reply_recipients(&init.me, cached, window, cx);
        }
        // the quote of a reply or forward: its pictures (cid:) were grey boxes
        if fresh
            && let Some((m, Some(b))) = &init.original
            && b.html.as_deref().is_some_and(|h| h.contains("cid:"))
        {
            view.load_quote_pictures(m.id.clone(), cx);
        }
        view.load_web_pictures(web_plan, cx);
        // back from the outbox or a draft: pictures that are only on the server draft
        if !fresh {
            view.load_draft_pictures(cx);
        }
        // a reply or a draft: the language of that person, when one was kept. later,
        // the shell is busy making this window (or tab) right now
        cx.defer_in(window, |v, _, cx| {
            v.follow_spell_memory(cx);
            v.follow_hours(cx);
        });
        // the AI panel open for the layout task, the demo answers it with a fixed text
        if init.demo && std::env::args().any(|a| a == "--demo-open=compose-layout") {
            view.ai.open = true;
        }
        // a reply made from a template with variables, filled in
        if init.demo && std::env::args().any(|a| a == "--demo-open=compose-template") {
            // later: the main window is still busy opening this one
            cx.defer_in(window, |v, window, cx| {
                v.use_template(Some(crate::demo_more::demo_template()), window, cx)
            });
        }
        if init.preview {
            view.preview_on = true;
            view.refresh_preview(cx);
        }
        // a new reply or forward: the pictures of the quote, a forward also its files.
        // A mail back from the outbox that never got them: fetch them again here, else
        // a plain Send now sends it without
        if let Some((o, body)) = reopen {
            view.originals_body = Some(body);
            view.fetch_original_files(o.message_id, o.files_too, cx);
        } else if fresh {
            match view.kind.clone() {
                // without own quote the server makes the forward (createforward) and
                // copies every file itself, ours on top were each file twice
                ComposeKind::Forward(_) if !view.own_quote => {
                    tracing::info!("compose: the server forward takes the files of the original itself");
                    view.status = Some(tr!("The files of the original go along, they show after the first save").into());
                }
                ComposeKind::Forward(id) => view.fetch_original_files(id, true, cx),
                ComposeKind::Reply(id) | ComposeKind::ReplyAll(id) => {
                    view.fetch_original_files(id, false, cx)
                }
                ComposeKind::New => {}
            }
        }
        view
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_old_draft_takes_only_the_eml_and_ics_it_has_now() {
        let f = |n: &str| mail::Attachment { name: n.into(), bytes: n.as_bytes().to_vec(), ..Default::default() };
        let files = [f("Budget.eml"), f("plan.pdf"), f("Meet.ICS")];
        let keys = super::old_item_keys(&files);
        assert_eq!(keys, [files[0].content_key(), files[2].content_key()]);
        // a .eml added after the open is not in it, so it goes up as a own file
        assert!(!keys.contains(&f("Other.eml").content_key()));
    }
}
