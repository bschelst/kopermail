// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The To, Cc and Bcc side of a new mail: suggestions, groups and the people of a reply.

use lang::tr;
use super::*;

/// The part after the last , or ; is what the suggestions are for.
pub(crate) fn last_token(text: &str) -> &str {
    text.rsplit([',', ';']).next().unwrap_or("").trim()
}

/// The last typed part, when it is worth looking up: 2 signs or more and not a
/// finished address.
pub(crate) fn suggest_token(text: &str) -> Option<String> {
    let token = last_token(text);
    let done = token.contains('@') && token.contains('.') && text.ends_with(' ');
    (token.chars().count() >= 2 && !done).then(|| token.to_owned())
}

/// The contact groups whose name fits the typed part, as suggestion lines.
fn group_matches(groups: &[settings::ContactGroup], token: &str) -> Vec<String> {
    let t = token.trim().to_lowercase();
    if t.is_empty() {
        return Vec::new();
    }
    groups
        .iter()
        .filter(|g| g.name.to_lowercase().contains(&t))
        .take(SUGGESTIONS as usize)
        .map(|g| format!("{}{} ({})", group_mark(), g.name, g.members.len()))
        .collect()
}

/// The members of the group a suggestion line stands for, None for a normal line.
fn group_members(groups: &[settings::ContactGroup], line: &str) -> Option<Vec<String>> {
    let rest = line.strip_prefix(group_mark())?;
    let name = rest.rsplit_once(" (").map_or(rest, |(n, _)| n);
    groups
        .iter()
        .find(|g| g.name == name)
        .map(|g| g.members.clone())
}

/// The people of a group in one short line: the names, else the addresses.
pub(super) fn group_line(members: &[String]) -> String {
    let names: Vec<String> = members
        .iter()
        .take(4)
        .map(|m| recips::shown_name(m))
        .collect();
    match members.len().saturating_sub(names.len()) {
        0 => names.join(", "),
        more => tr!("{names} and {more} more", names = names.join(", "), more = more),
    }
}

/// The finds of the server after the own ones, no address two times.
pub(crate) fn merge_found(list: &mut Vec<String>, found: Vec<String>) {
    let key = |r: &str| mail::bare_address(r).unwrap_or(r).to_ascii_lowercase();
    let mut seen: std::collections::HashSet<String> = list.iter().map(|r| key(r)).collect();
    for r in found {
        if seen.insert(key(&r)) {
            list.push(r);
        }
    }
    list.truncate(SUGGESTIONS as usize * 2);
}

/// The loaded contacts of the main window that fit the typed part, "Name <address>".
/// They help offline and in the demo, where the cache of addresses is empty.
pub(crate) fn contact_matches(list: &[mail::contacts::Contact], token: &str) -> Vec<String> {
    let t = token.trim().to_lowercase();
    if t.is_empty() {
        return Vec::new();
    }
    list.iter()
        .filter(|c| {
            c.display_name.to_lowercase().contains(&t)
                || c.emails.iter().any(|e| e.to_lowercase().contains(&t))
        })
        .filter_map(|c| {
            let a = c.emails.first()?;
            Some(if c.display_name.is_empty() {
                a.clone()
            } else {
                format!("{} <{a}>", c.display_name)
            })
        })
        .take(SUGGESTIONS as usize)
        .collect()
}

/// "Name <address>" lines that fit the typed part, at most SUGGESTIONS.
fn line_matches(list: &[String], token: &str) -> Vec<String> {
    let t = token.trim().to_lowercase();
    if t.is_empty() {
        return Vec::new();
    }
    list.iter()
        .filter(|l| l.to_lowercase().contains(&t))
        .take(SUGGESTIONS as usize)
        .cloned()
        .collect()
}

/// The made-up people of the demo, it has no address book.
pub(crate) fn demo_matches(demo: bool, token: &str) -> Vec<String> {
    if !demo {
        return Vec::new();
    }
    let (to, cc) = crate::demo::many_recipients();
    let all: Vec<String> = to.into_iter().chain(cc).collect();
    line_matches(&all, token)
}

/// What the own cache knows for the typed part, right away.
pub(crate) fn cached_suggestions(store: &Mutex<Store>, token: &str) -> Vec<String> {
    store
        .lock()
        .ok()
        .and_then(|s| s.suggest_addresses(token, SUGGESTIONS).ok())
        .unwrap_or_default()
}

/// The address book of the server, after a short pause so not every key does a call.
/// None when the lookup failed.
pub(crate) async fn server_suggestions(
    timer: gpui::BackgroundExecutor,
    rt: Arc<Runtime>,
    h: SessionHandle,
    token: String,
) -> Option<Vec<String>> {
    // wait for the typing to stop, not one request per key
    timer.timer(Duration::from_millis(300)).await;
    let task = rt.spawn(async move { mail::people::search_people(&h, &token, SUGGESTIONS).await });
    match task.await {
        Ok(Ok(v)) => Some(v),
        Ok(Err(e)) => {
            tracing::debug!("address book: {e:#}");
            None
        }
        Err(_) => None,
    }
}

pub(crate) fn with_suggestion(text: &str, pick: &str) -> String {
    let keep = match text.rfind([',', ';']) {
        Some(i) => &text[..=i],
        None => "",
    };
    let keep = keep.trim_end();
    if keep.is_empty() {
        format!("{pick}; ")
    } else {
        format!("{keep} {pick}; ")
    }
}

/// Who a reply goes to from what is in the cache: the sender, and for reply all also
/// the To and Cc of the mail, without me.
pub(super) fn cached_recipients(
    original: Option<&(MessageSummary, Option<outlook_core::MessageBody>)>,
    kind: &ComposeKind,
    me: &str,
) -> (Vec<String>, Vec<String>) {
    let Some((m, body)) = original else {
        return (Vec::new(), Vec::new());
    };
    let all = matches!(kind, ComposeKind::ReplyAll(_));
    let mine =
        |r: &String| !me.is_empty() && mail::bare_address(r).unwrap_or(r).eq_ignore_ascii_case(me);
    let sender = match (m.from.trim(), m.from_address.trim()) {
        (_, "") => None,
        ("", a) => Some(a.to_owned()),
        (n, a) if n.eq_ignore_ascii_case(a) => Some(a.to_owned()),
        (n, a) => Some(format!("{n} <{a}>")),
    };
    let mut to: Vec<String> = sender.into_iter().collect();
    let mut cc = Vec::new();
    if all && let Some(b) = body {
        to.extend(b.to.iter().filter(|r| !mine(r)).cloned());
        cc.extend(b.cc.iter().filter(|r| !mine(r)).cloned());
    }
    (to, cc)
}

impl ComposeView {
    /// Addresses from the own cache at once, the address book of the server a moment
    /// later on top of it.
    pub(super) fn suggest(
        &mut self,
        field: AddressField,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.suggest_for = Some(field);
        self._lookup = None;
        let Some(token) = suggest_token(text) else {
            self.suggestions = Vec::new();
            return;
        };
        // the contact groups first, then the people
        self.suggestions = Vec::new();
        if let Some(shell) = self.shell.upgrade() {
            let s = shell.read(cx);
            self.suggestions = group_matches(&s.settings.mail.contact_groups, &token);
            merge_found(
                &mut self.suggestions,
                cached_suggestions(&self.store, &token),
            );
            let mine = contact_matches(&s.people.list, &token);
            merge_found(&mut self.suggestions, mine);
        } else {
            self.suggestions = cached_suggestions(&self.store, &token);
        }
        merge_found(&mut self.suggestions, demo_matches(self.demo, &token));
        let (Some(h), false) = (self.handle.clone(), self.demo) else {
            return;
        };
        let rt = self.rt.clone();
        self._lookup = Some(cx.spawn_in(window, async move |this, cx| {
            let timer = cx.background_executor().clone();
            let Some(found) = server_suggestions(timer, rt, h, token).await else {
                return;
            };
            let _ = this.update_in(cx, |view, _, cx| {
                if view.suggest_for != Some(field) {
                    return;
                }
                merge_found(&mut view.suggestions, found);
                cx.notify();
            });
        }));
    }

    /// The contacts of the main window, "Name <address>", for the address book menu.
    pub(crate) fn address_book(&self, cx: &mut gpui::App) -> Vec<String> {
        let Some(shell) = self.shell.upgrade() else {
            return Vec::new();
        };
        let list: Vec<String> = shell
            .read(cx)
            .people
            .list
            .iter()
            .filter_map(|c| {
                let a = c.emails.first()?;
                Some(if c.display_name.is_empty() {
                    a.clone()
                } else {
                    format!("{} <{a}>", c.display_name)
                })
            })
            .collect();
        if list.is_empty() {
            // not loaded yet: ask it now, the next open of the menu has them
            shell.update(cx, |s, cx| {
                if !s.people.loaded && !s.people.loading {
                    s.load_people(cx);
                }
            });
        }
        list
    }

    /// A picked suggestion as recipient. A group: all its people, by click and by Enter.
    pub(crate) fn add_picked(&mut self, field: AddressField, pick: &str, cx: &mut Context<Self>) {
        let members = self
            .shell
            .upgrade()
            .and_then(|s| group_members(&s.read(cx).settings.mail.contact_groups, pick));
        match members {
            Some(list) => {
                for m in list {
                    self.recips.add(field, &m);
                }
            }
            // a group line that is no group anymore (changed in between): add nothing
            None if pick.starts_with(group_mark()) => {}
            None => {
                self.recips.add(field, pick);
            }
        }
    }

    fn pick_suggestion(&mut self, pick: String, window: &mut Window, cx: &mut Context<Self>) {
        let field = self.suggest_for.unwrap_or(AddressField::To);
        let state = self.field_input(field);
        // the typed part goes, the picked person is a token
        self.add_picked(field, &pick, cx);
        state.update(cx, |s, cx| {
            s.set_value("", window, cx);
            s.focus(window, cx);
        });
        self.suggestions.clear();
        self.recipients_changed(cx);
        cx.notify();
    }

    /// A reply shows who it goes to, like outlook. The cached mail fills To and Cc at
    /// once, the server answer (reply-to, the exact lists) replaces them when it comes.
    /// That took up to 30 seconds on a slow session, with a empty To all that time.
    /// Until the answer is there the server fills the recipients itself, so a failed
    /// lookup still sends to the sender.
    pub(super) fn fill_reply_recipients(
        &mut self,
        me: &str,
        cached: (Vec<String>, Vec<String>),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (id, all) = match &self.kind {
            ComposeKind::Reply(id) => (id.clone(), false),
            ComposeKind::ReplyAll(id) => (id.clone(), true),
            _ => return,
        };
        // the cached people now, remembered so the server answer can take their place
        self.reply_put = self.put_reply_people(cached, &[], cx);
        let h = self.handle.clone();
        let me = me.to_owned();
        self.people_coming = h.is_some();
        let task = self.rt.spawn(async move {
            match h {
                Some(h) => mail::reply_recipients(&h, &id, all, &me).await,
                None => Err(anyhow::anyhow!("no session")),
            }
        });
        cx.spawn_in(window, async move |this, cx| {
            let found = task.await;
            let _ = this.update(cx, |view, _| view.people_coming = false);
            let found = match found {
                Ok(Ok(v)) => v,
                Ok(Err(e)) => {
                    tracing::warn!("reply recipients not found, the cached mail stays: {e:#}");
                    return;
                }
                Err(e) => {
                    tracing::warn!("reply recipients task: {e}");
                    return;
                }
            };
            if found.0.is_empty() && found.1.is_empty() {
                return;
            }
            let _ = this.update(cx, |view, cx| {
                let early = std::mem::take(&mut view.reply_put);
                view.put_reply_people(found, &early, cx);
                view.exact_recipients = true;
                cx.notify();
            });
        })
        .detach();
    }

    /// Puts the people of a reply in To and Cc, first. `replaces` are the keys of people
    /// put there before by this (the cached ones): those go, what the user typed stays.
    /// Gives the keys of the people it put.
    fn put_reply_people(
        &mut self,
        (to, cc): (Vec<String>, Vec<String>),
        replaces: &[String],
        cx: &mut Context<Self>,
    ) -> Vec<String> {
        if to.is_empty() && cc.is_empty() {
            return Vec::new();
        }
        // a reply all leaves out the other addresses of the account too, but
        // not the one it answers to (a reply on an own mail sent from an alias)
        let all = matches!(self.kind, ComposeKind::ReplyAll(_));
        let own: Vec<String> = self
            .senders
            .iter()
            .map(|s| settings::sender_address(s))
            .collect();
        let mine = |r: &String| all && own.contains(&settings::sender_address(r));
        // the user took this one off while the server was busy: it stays off
        let mut off = recips::taken_off(replaces, &self.recips);
        // and who was taken off before the draft was closed
        off.extend(self.recipients_off.iter().cloned());
        let stays = |r: &String| !off.contains(&recips::key_of(r));
        let to: Vec<String> = to
            .into_iter()
            .enumerate()
            .filter(|(i, r)| *i == 0 || !mine(r))
            .map(|(_, r)| r)
            .filter(&stays)
            .collect();
        let cc: Vec<String> = cc.into_iter().filter(|r| !mine(r) && stays(r)).collect();
        let (to, cc) = (
            recips::with_names(&to, &self.name_stores),
            recips::with_names(&cc, &self.name_stores),
        );
        let put: Vec<String> = to.iter().chain(&cc).map(|r| recips::key_of(r)).collect();
        let join = |a: Vec<String>, b: &[String]| {
            let mut seen = std::collections::HashSet::new();
            a.into_iter()
                .chain(
                    b.iter()
                        .filter(|r| !replaces.contains(&recips::key_of(r)))
                        .cloned(),
                )
                .filter(|r| seen.insert(recips::key_of(r)))
                .collect::<Vec<_>>()
        };
        self.recips.to = join(to, &self.recips.to);
        self.recips.cc = join(cc, &self.recips.cc);
        auto_copies::drop_doubles(&mut self.recips, &self.auto_keys);
        // somebody of the original is not there for the automatic copy only
        self.auto_keys.retain(|k| !put.contains(k));
        self.recipients_changed(cx);
        cx.notify();
        put
    }

    /// The people for the typed part, like the @ list: avatar, name, address.
    pub(super) fn suggestion_list(
        &self,
        p: &theme::Palette,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let mut list = v_flex()
            .id("suggestions")
            .occlude()
            .w(crate::theme::spx(360.))
            .max_h(px(320.))
            .overflow_y_scroll()
            .border_1()
            .border_color(p.border)
            .bg(p.raised)
            .text_color(p.text)
            .shadow_md();
        let groups = self
            .shell
            .upgrade()
            .map(|sh| sh.read(cx).settings.mail.contact_groups.clone())
            .unwrap_or_default();
        for (i, s) in self.suggestions.iter().enumerate() {
            let pick = s.clone();
            let hover = p.selected;
            // a group: under its name who is in it, not the name two times
            let (name, addr, photo) = match group_members(&groups, s) {
                Some(members) => (s.clone(), group_line(&members), None),
                None => {
                    let addr = recips::address_of(s);
                    let photo = self.photo_of(&addr, cx);
                    (recips::shown_name(s), addr, photo)
                }
            };
            list = list.child(
                div()
                    .id(("suggestion", i))
                    .cursor_pointer()
                    .hover(move |st| st.bg(hover))
                    .on_mouse_down(
                        gpui::MouseButton::Left,
                        cx.listener(move |v, _, window, cx| {
                            v.pick_suggestion(pick.clone(), window, cx);
                        }),
                    )
                    .child(recip_field::person_row(
                        &name,
                        &addr,
                        photo,
                        self.scale,
                        i == 0,
                        p,
                    )),
            );
        }
        list
    }
}

#[cfg(test)]
mod cached_tests {
    use super::*;

    fn original(from: &str, addr: &str) -> (MessageSummary, Option<outlook_core::MessageBody>) {
        let m: MessageSummary = serde_json::from_value(serde_json::json!({
            "id": "m1", "folder_id": "f", "subject": "s", "from": from, "preview": "",
            "received": 0, "is_read": true, "flagged": false, "has_attachments": false,
            "from_address": addr,
        }))
        .unwrap();
        let body = outlook_core::MessageBody {
            to: vec!["Me <me@x.com>".into(), "Ann <ann@x.com>".into()],
            cc: vec!["bob@x.com".into(), "ME@X.COM".into()],
            ..Default::default()
        };
        (m, Some(body))
    }

    #[test]
    fn reply_goes_to_the_sender_only() {
        let o = original("Team Lead", "lead@x.com");
        let (to, cc) = cached_recipients(Some(&o), &ComposeKind::Reply("m1".into()), "me@x.com");
        assert_eq!(to, ["Team Lead <lead@x.com>"]);
        assert!(cc.is_empty());
    }

    #[test]
    fn reply_all_adds_the_others_without_me() {
        let o = original("Last, First", "lead@x.com");
        let (to, cc) = cached_recipients(Some(&o), &ComposeKind::ReplyAll("m1".into()), "me@x.com");
        assert_eq!(to, ["Last, First <lead@x.com>", "Ann <ann@x.com>"]);
        assert_eq!(cc, ["bob@x.com"]);
    }

    #[test]
    fn no_address_or_no_mail_gives_nothing() {
        let o = original("Someone", "");
        let kind = ComposeKind::Reply("m1".into());
        assert_eq!(cached_recipients(Some(&o), &kind, "me@x.com").0.len(), 0);
        assert_eq!(cached_recipients(None, &kind, "me@x.com"), (vec![], vec![]));
        // name same as the address: no "a <a>"
        let o = original("lead@x.com", "lead@x.com");
        assert_eq!(cached_recipients(Some(&o), &kind, "").0, ["lead@x.com"]);
    }
}

#[cfg(test)]
mod group_tests {
    use super::*;

    #[test]
    fn the_line_under_a_group_names_its_people() {
        let few = vec!["Ana <a@x.com>".to_owned(), "b@x.com".to_owned()];
        assert_eq!(group_line(&few), "Ana, b@x.com");
        let many: Vec<String> = (0..6).map(|i| format!("p{i}@x.com")).collect();
        assert_eq!(
            group_line(&many),
            "p0@x.com, p1@x.com, p2@x.com, p3@x.com and 2 more"
        );
    }

    #[test]
    fn a_group_is_suggested_and_gives_its_people() {
        let groups = vec![settings::ContactGroup {
            name: "Team (old)".into(),
            members: vec!["ana@x.com".into(), "Bob <bob@x.com>".into()],
        }];
        let lines = group_matches(&groups, "tea");
        assert_eq!(lines, ["Group · Team (old) (2)"]);
        assert_eq!(group_members(&groups, &lines[0]).unwrap().len(), 2);
        // a normal person is no group
        assert_eq!(group_members(&groups, "Ana <ana@x.com>"), None);
        assert!(group_matches(&groups, "zzz").is_empty());
    }
}
