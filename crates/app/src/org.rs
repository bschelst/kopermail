// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Org Explorer in the app: the managers above somebody, the person, the colleagues
//! with the same manager and the people that report to them. When the server does not
//! give the directory to this session, the page says so and offers the web version.

use lang::{tr, trn};
use gpui::{
    Context, Div, FontWeight, InteractiveElement as _, IntoElement, ParentElement,
    StatefulInteractiveElement as _, Styled, div, prelude::FluentBuilder as _, px,
};
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{Disableable as _, Sizable as _, h_flex, v_flex};
use mail::org::{OrgUnavailable, OrgView, Person};

use crate::account_pick::Page;
use crate::ribbon::{self, PageGroup};
use crate::state::Shell;
use crate::theme::Palette;

/// every person card in the chart is this wide, the open one too, like outlook
const CARD_W: f32 = 480.;
const FOCUS_AVATAR: f32 = 56.;

const ORG_WEB: &str = "https://outlook.office.com/orgexplorer/";

#[derive(Default)]
pub struct OrgState {
    pub view: Option<OrgView>,
    pub loading: bool,
    /// who is loading now, for "Loading Dana..." (known when clicked on the chart)
    pub loading_name: Option<String>,
    /// the server has no directory for us, only the web page works
    pub unavailable: bool,
    pub error: Option<String>,
    /// the people looked at before, for back
    pub history: Vec<Option<String>>,
    pub current: Option<String>,
    /// the whole chain of managers, else only the nearest ones and "show n more"
    pub all_managers: bool,
    /// how many colleagues and reports show, a big team comes a page at a time
    pub peers_shown: usize,
    pub reports_shown: usize,
    /// the account picked in the header, None: the open one
    pub account: Option<String>,
    /// graph answered before: asked first from then on
    pub via_graph: bool,
    /// per account the charts seen before, read from disk the first time
    pub cache: std::collections::HashMap<String, OrgCache>,
}

/// The charts of one account seen before, kept in the cache folder of the app, so a
/// chart shows at once (also after a restart) and is asked again in the background.
#[derive(Clone, Default, serde::Serialize, serde::Deserialize)]
pub struct OrgCache {
    /// graph is the route that works for this account
    #[serde(default)]
    pub graph: bool,
    /// "me" or the address or id: (unix seconds, the chart)
    #[serde(default)]
    pub views: std::collections::HashMap<String, (i64, OrgView)>,
}

/// a chart younger than this is not asked again
const FRESH_SECS: i64 = 3600;
/// at most this many charts per account in the cache
const MAX_CACHED: usize = 200;

fn cache_file(acct: &str) -> Option<std::path::PathBuf> {
    // account ids are safe folder names (checked in the settings)
    let ok = !acct.is_empty()
        && acct
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
    ok.then(|| settings::project_dirs().ok())
        .flatten()
        .map(|d| d.cache_dir().join("org").join(format!("{acct}.json")))
}

fn read_cache(acct: &str) -> OrgCache {
    cache_file(acct)
        .and_then(|p| std::fs::read(p).ok())
        .filter(|b| b.len() < 20 * 1024 * 1024)
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default()
}

/// The org cache of an account away (the account is removed).
pub(crate) fn forget_cache(acct: &str) {
    if let Some(p) = cache_file(acct) {
        let _ = std::fs::remove_file(p);
    }
}

fn write_cache(acct: &str, c: &OrgCache) {
    let Some(path) = cache_file(acct) else {
        return;
    };
    let write = || -> anyhow::Result<()> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        // a temp file of its own and then rename: two writes at the same time (they
        // run in the background now) gave else a half file
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let tmp = path.with_extension(format!("tmp{}-{n}", std::process::id()));
        std::fs::write(&tmp, serde_json::to_vec(c)?)?;
        if let Err(e) = std::fs::rename(&tmp, &path) {
            let _ = std::fs::remove_file(&tmp);
            return Err(e.into());
        }
        Ok(())
    };
    if let Err(e) = write() {
        tracing::debug!("org cache not written: {e:#}");
    }
}

/// managers shown before "show n more"
const NEAR_MANAGERS: usize = 2;

impl Shell {
    pub fn open_org(&mut self, cx: &mut Context<Self>) {
        self.view = crate::state::View::Org;
        if self.org.view.is_none() && !self.org.loading && !self.org.unavailable {
            self.load_org(None, false, cx);
        }
        cx.notify();
    }

    /// Show the org around `who` (an address or id), None for yourself.
    pub fn load_org(&mut self, who: Option<String>, remember: bool, cx: &mut Context<Self>) {
        let Some(acct) = self.shown_account(Page::Org, self.org.account.as_deref()) else {
            self.org.error = Some(Page::Org.needs().into());
            cx.notify();
            return;
        };
        let Some(h) = self.handle_for(&acct) else {
            // "that account" pointed at nothing on the page, say which one
            self.org.error = Some(tr!(
                "Sign in to {acct} to see the org chart", acct = self.account_name(&acct)));
            return;
        };
        // the cache file is read once per account, off the ui thread (can be big)
        if !self.org.cache.contains_key(&acct) {
            self.org.loading = true;
            let read_acct = acct.clone();
            let read = cx
                .background_executor()
                .spawn(async move { read_cache(&read_acct) });
            cx.spawn(async move |this, cx| {
                let c = read.await;
                let _ = this.update(cx, |s, cx| {
                    s.org.loading = false;
                    s.org.cache.entry(acct).or_insert(c);
                    s.load_org(who, remember, cx);
                });
            })
            .detach();
            cx.notify();
            return;
        }
        if remember {
            self.org.history.push(self.org.current.clone());
        }
        // somebody else: the long chain folds again
        self.org.all_managers = false;
        self.org.peers_shown = CHIP_PAGE;
        self.org.reports_shown = CHIP_PAGE;
        self.org.error = None;
        // seen before: at once from the cache; young enough, then that is it
        let key = who.clone().unwrap_or_else(|| "me".into());
        let now = chrono::Utc::now().timestamp();
        let cached = self
            .org
            .cache
            .entry(acct.clone())
            .or_default();
        let graph_known = cached.graph;
        if let Some((ts, v)) = cached.views.get(&key) {
            self.org.view = Some(v.clone());
            self.org.current = who.clone();
            self.org.unavailable = false;
            if now - ts < FRESH_SECS {
                self.org.loading = false;
                cx.notify();
                return;
            }
        }
        // not in the cache: the card of the person before goes at once, the loading
        // page comes. Before the old card stayed seconds long and nothing said a click
        // was taken (the small spinner came only after the next redraw)
        if !cached.views.contains_key(&key) {
            self.org.loading_name = who
                .as_deref()
                .and_then(|w| self.org.view.as_ref().and_then(|v| name_in(v, w)));
            self.org.view = None;
        }
        self.org.loading = true;
        cx.notify();
        let target = who.clone();
        let graph_first = self.org.via_graph || graph_known;
        let (cache_acct, cache_key) = (acct.clone(), key.clone());
        let task = self
            .rt
            .spawn(async move { mail::org::chain_via(&h, target.as_deref(), graph_first).await });
        cx.spawn(async move |this, cx| {
            let out = task.await;
            let _ = this.update(cx, |s, cx| {
                s.org.loading = false;
                match out {
                    Ok(Ok((v, graph))) => {
                        // into the cache of the account, the oldest out past the limit
                        let c = s.org.cache.entry(cache_acct.clone()).or_default();
                        c.graph = graph;
                        c.views
                            .insert(cache_key, (chrono::Utc::now().timestamp(), v.clone()));
                        while c.views.len() > MAX_CACHED {
                            let oldest = c
                                .views
                                .iter()
                                .min_by_key(|(_, (t, _))| *t)
                                .map(|(k, _)| k.clone());
                            match oldest {
                                Some(k) => c.views.remove(&k),
                                None => break,
                            };
                        }
                        // json + disk write on a other thread, not in the ui
                        let snap = c.clone();
                        let to = cache_acct.clone();
                        cx.background_executor()
                            .spawn(async move { write_cache(&to, &snap) })
                            .detach();
                        s.org.view = Some(v);
                        s.org.current = who;
                        s.org.via_graph = graph;
                    }
                    Ok(Err(e)) if e.downcast_ref::<OrgUnavailable>().is_some() => {
                        s.org.unavailable = true;
                    }
                    Ok(Err(e)) => s.org.error = Some(format!("{e:#}")),
                    Err(e) => s.org.error = Some(format!("{e}")),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Find somebody by name: the first hit of the address book opens in the chart.
    fn ask_org_person(&mut self, window: &mut gpui::Window, cx: &mut Context<Self>) {
        self.ask_text(
            tr!("Find a person"),
            tr!("A name or an address of your organisation."),
            tr!("Name"),
            tr!("Show"),
            |s, q, cx| {
                let Some(acct) = s.shown_account(Page::Org, s.org.account.as_deref()) else {
                    return;
                };
                let Some(h) = s.handle_for(&acct) else {
                    return;
                };
                let task =
                    s.rt.spawn(async move { mail::people::search_people(&h, &q, 5).await });
                cx.spawn(async move |this, cx| {
                    let hit = task.await.ok().and_then(Result::ok).and_then(|l| {
                        l.into_iter()
                            .find_map(|p| mail::bare_address(&p).map(str::to_owned))
                    });
                    let _ = this.update(cx, |s, cx| match hit {
                        Some(addr) => {
                            s.load_org(Some(addr), true, cx);
                        }
                        None => {
                            s.notice = Some(tr!("Nobody found with that name").into());
                            cx.notify();
                        }
                    });
                })
                .detach();
            },
            window,
            cx,
        );
    }

    fn org_back(&mut self, cx: &mut Context<Self>) {
        if let Some(prev) = self.org.history.pop() {
            self.load_org(prev, false, cx);
        }
    }

    /// Home of the org ribbon.
    fn org_home(&self, _: &Palette, cx: &mut Context<Self>) -> Vec<PageGroup> {
        let me = ribbon::sized("org-home", IconName::User, tr!("Me"), true)
            .tooltip(tr!("Back to yourself"))
            .on_click(cx.listener(|this, _, _, cx| this.load_org(None, true, cx)))
            .into_any_element();
        // nothing looked at before: nothing to go back to
        let back = ribbon::sized("org-back", IconName::ChevronLeft, tr!("Back"), true)
            .disabled(self.org.history.is_empty())
            .on_click(cx.listener(|this, _, _, cx| this.org_back(cx)))
            .into_any_element();
        let find = ribbon::sized("org-find", IconName::Search, tr!("Find a person"), true)
            .on_click(cx.listener(|this, _, window, cx| this.ask_org_person(window, cx)))
            .into_any_element();
        let web = ribbon::sized("org-web", IconName::ExternalLink, tr!("Open on the web"), true)
            .tooltip(tr!("The full Org Explorer in your browser"))
            .on_click(cx.listener(|_, _, _, cx| cx.open_url(ORG_WEB)))
            .into_any_element();
        vec![
            (tr!("Navigate"), vec![me, back], vec![]),
            (tr!("Find"), vec![find], vec![]),
            (tr!("Web"), vec![web], vec![]),
        ]
    }

    /// Org has no own view options, View has only the general part.
    fn org_view(&self, _: &Palette, _: &mut Context<Self>) -> Vec<PageGroup> {
        Vec::new()
    }

    pub fn org_body(&self, p: &Palette, cx: &mut Context<Self>) -> Div {
        let body = if self.org.unavailable {
            v_flex()
                .gap_3()
                .items_center()
                .pt_10()
                .child(
                    div()
                        .text_lg()
                        .child(tr!("The org chart is not available in this session")),
                )
                .child(
                    div()
                        .text_sm()
                        .text_color(p.muted)
                        .child(tr!("Microsoft does not give the directory to the mail sign-in here.")),
                )
                .child(
                    Button::new("org-web-big")
                        .label(tr!("Open Org Explorer in the browser"))
                        .primary()
                        .on_click(cx.listener(|_, _, _, cx| cx.open_url(ORG_WEB))),
                )
        } else if let Some(v) = &self.org.view {
            self.org_chart(v, p, cx)
        } else if self.org.error.is_none() {
            let text = match &self.org.loading_name {
                Some(n) => tr!("Loading {n}...", n = n),
                None => tr!("Loading the org chart...").to_owned(),
            };
            crate::ui::page_busy(text, p)
        } else {
crate::ui::empty_state(
                IconName::Network,
                self.org.error.clone().unwrap_or_default(),
                p,
            )
        };
        v_flex()
            .size_full()
            .child(self.page_top(false, Self::org_home, Self::org_view, p, cx))
            .child(
                div()
                    .id("org-scroll")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .p_6()
                    // a reload over the chart that is there
                    .when(self.org.loading && self.org.view.is_some(), |d| {
                        d.child(crate::ui::busy(tr!("Loading..."), p))
                    })
                    .child(body),
            )
    }

    fn org_chart(&self, v: &OrgView, p: &Palette, cx: &mut Context<Self>) -> Div {
        let mut col = v_flex().items_center().gap_2();
        // the top of the chain first; a long chain shows the nearest ones, like outlook
        let hidden = if self.org.all_managers {
            0
        } else {
            v.managers.len().saturating_sub(NEAR_MANAGERS)
        };
        if hidden > 0 {
            col = col
                .child(
                    Button::new("org-more")
                        .label(tr!("Show {hidden} more", hidden = hidden))
                        .small()
                        .outline()
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.org.all_managers = true;
                            cx.notify();
                        })),
                )
                .child(div().w(px(1.)).h(px(16.)).bg(p.border));
        }
        for (i, m) in v.managers.iter().rev().enumerate().skip(hidden) {
            col = col
                .child(self.person_card(("mgr", i), m, p, cx))
                .child(div().w(px(1.)).h(px(16.)).bg(p.border));
        }
        col = col.child(self.focus_card(&v.person, p, cx));
        if !v.peers.is_empty() {
            let boss = v
                .managers
                .first()
                .map(|m| m.name.clone())
                .unwrap_or_default();
            col = col
                .child(
                    div()
                        .pt_4()
                        .text_sm()
                        .text_color(p.muted)
                        .child(tr!("Also reporting to {boss}", boss = boss)),
                )
                .child(self.person_chips("peer", page_of(&v.peers, self.org.peers_shown), p, cx))
                .children(self.more_chips("peer-more", v.peers.len(), self.org.peers_shown, cx, |o| {
                    &mut o.peers_shown
                }));
        }
        if !v.reports.is_empty() {
            col = col
                .child(
                    div()
                        .pt_4()
                        .text_sm()
                        .text_color(p.muted)
                        .child(tr!("Reporting to {name}", name = v.person.name)),
                )
                .child(self.person_chips("report", page_of(&v.reports, self.org.reports_shown), p, cx))
                .children(self.more_chips(
                    "report-more",
                    v.reports.len(),
                    self.org.reports_shown,
                    cx,
                    |o| &mut o.reports_shown,
                ));
        }
        col
    }

    fn person_card(
        &self,
        id: (&'static str, usize),
        who: &Person,
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let target = if who.address.is_empty() {
            who.id.clone()
        } else {
            who.address.clone()
        };
        let (raised, accent) = (p.raised, p.accent);
        h_flex()
            .id(id)
            .w(px(CARD_W))
            .gap_3()
            .p_4()
            .bg(p.surface)
            .border_1()
            .border_color(p.border)
            .shadow(card_shadow(p, false))
            .cursor_pointer()
            .hover(move |s| s.bg(raised).border_color(accent))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.load_org(Some(target.clone()), true, cx)
            }))
            .child(crate::views::avatar::avatar(
                &who.name,
                self.photos.get(&who.address),
                44.,
                self.scale,
            ))
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(who.name.clone()),
                    )
                    .when(!who.title.is_empty(), |d| {
                        d.child(div().text_sm().text_color(p.muted).child(who.title.clone()))
                    })
                    .when(!who.department.is_empty(), |d| {
                        d.child(
                            div()
                                .text_sm()
                                .text_color(p.muted)
                                .child(who.department.clone()),
                        )
                    })
                    .when(!who.office.is_empty(), |d| {
                        d.child(
                            div()
                                .text_xs()
                                .text_color(p.muted)
                                .child(who.office.clone()),
                        )
                    }),
            )
    }

    /// The open person, compact like the org explorer of outlook: photo, name, job and
    /// where, with the mail actions under it. As wide as the cards above it.
    fn focus_card(&self, who: &Person, p: &Palette, cx: &mut Context<Self>) -> impl IntoElement {
        let mail = who.address.clone();
        let copy = who.address.clone();
        let muted = p.muted;
        // the texts can be selected and copied, like in a mail
        let esc = crate::people::view::md_escape;
        let sel = |id: &'static str, text: &str| crate::ai::answer_view(id, &esc(text));
        // one fact with a small icon in front, left out when empty
        let fact = |id: &'static str, icon: IconName, text: String| {
            (!text.trim().is_empty()).then(|| {
                h_flex()
                    .gap_2()
                    .items_center()
                    .text_sm()
                    .text_color(muted)
                    .child(gpui_kit::component::Icon::new(icon).size(px(14.)))
                    .child(div().flex_1().min_w_0().child(sel(id, &text)))
            })
        };
        let org_line = [who.department.as_str(), who.company.as_str()]
            .into_iter()
            .filter(|t| !t.trim().is_empty())
            .collect::<Vec<_>>()
            .join(" · ");
        let place = [who.office.as_str(), who.location.as_str()]
            .into_iter()
            .filter(|t| !t.trim().is_empty())
            .collect::<Vec<_>>()
            .join(", ");
        let info = v_flex()
            .flex_1()
            .min_w_0()
            .gap_0p5()
            .child(
                div()
                    .text_lg()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(p.text)
                    .child(sel("org-f-name", &who.name)),
            )
            .when(!who.title.is_empty(), |d| {
                d.child(div().text_sm().text_color(p.text).child(sel("org-f-title", &who.title)))
            })
            .when(!org_line.is_empty(), |d| {
                d.child(div().text_sm().text_color(muted).child(sel("org-f-org", &org_line)))
            })
            .child(
                v_flex()
                    .pt_2()
                    .gap_1()
                    .children(fact("org-f-mail", IconName::Mail, who.address.clone()))
                    .children(
                        who.phones
                            .first()
                            .and_then(|ph| fact("org-f-phone", IconName::User, ph.clone())),
                    )
                    .children(fact("org-f-place", IconName::MapPin, place)),
            );
        let actions = h_flex()
            .gap_2()
            .px_4()
            .py_3()
            .border_t_1()
            .border_color(p.border)
            .when(!mail.is_empty(), |d| {
                d.child(
                    Button::new("org-mail")
                        .icon(IconName::Mail)
                        .label(tr!("Send mail"))
                        .small()
                        .primary()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            this.compose_to(mail.clone(), cx)
                        })),
                )
                .child(
                    Button::new("org-copy")
                        .icon(IconName::Copy)
                        .label(tr!("Copy address"))
                        .small()
                        .outline()
                        .on_click(move |_, _, cx| {
                            cx.write_to_clipboard(gpui::ClipboardItem::new_string(copy.clone()))
                        }),
                )
            });
        // a thin bar in the theme colour at the left marks the open person
        h_flex()
            .id("org-focus")
            .w(px(CARD_W))
            .items_stretch()
            .bg(p.surface)
            .border_1()
            .border_color(p.border)
            // the open person stands out a bit more than the others
            .shadow(card_shadow(p, true))
            .child(div().w(px(3.)).flex_none().bg(p.accent))
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .child(
                        h_flex()
                            .items_start()
                            .gap_4()
                            .p_4()
                            .child(crate::views::avatar::avatar(
                                &who.name,
                                self.photos.get(&who.address),
                                FOCUS_AVATAR,
                                self.scale,
                            ))
                            .child(info),
                    )
                    .child(actions),
            )
    }

    /// "Show 24 more (80 left)" under a list that is cut, None when all of it shows
    fn more_chips(
        &self,
        id: &'static str,
        total: usize,
        shown: usize,
        cx: &mut Context<Self>,
        field: fn(&mut OrgState) -> &mut usize,
    ) -> Option<Button> {
        let left = total.saturating_sub(shown.max(CHIP_PAGE));
        (left > 0).then(|| {
            Button::new(id)
                .label(tr!("Show {n} more ({left} left)", n = left.min(CHIP_PAGE), left = left))
                .small()
                .outline()
                .on_click(cx.listener(move |this, _, _, cx| {
                    let n = field(&mut this.org);
                    *n = (*n).max(CHIP_PAGE) + CHIP_PAGE;
                    cx.notify();
                }))
        })
    }

    fn person_chips(
        &self,
        kind: &'static str,
        list: &[Person],
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> Div {
        let mut row = h_flex()
            .flex_wrap()
            .justify_center()
            .gap_2()
            .max_w(px(900.));
        // the charts seen before tell how many people report to somebody
        let cache = self
            .shown_account(Page::Org, self.org.account.as_deref())
            .and_then(|a| self.org.cache.get(&a));
        for (i, who) in list.iter().take(60).enumerate() {
            let below = cache.and_then(|c| known_reports(c, who)).filter(|n| *n > 0);
            let target = if who.address.is_empty() {
                who.id.clone()
            } else {
                who.address.clone()
            };
            let hover = p.raised;
            row = row.child(
                h_flex()
                    .id((kind, i))
                    .gap_2()
                    .px_3()
                    .py_1p5()
                    .bg(p.surface)
                    .border_1()
                    .border_color(p.border)
                    .shadow(card_shadow(p, false))
                    .cursor_pointer()
                    .hover(move |s| s.bg(hover))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.load_org(Some(target.clone()), true, cx)
                    }))
                    .child(crate::views::avatar::avatar(
                        &who.name,
                        self.photos.get(&who.address),
                        24.,
                        self.scale,
                    ))
                    .child(div().text_sm().child(who.name.clone()))
                    .children(below.map(|n| {
                        div()
                            .px_1p5()
                            .rounded_full()
                            .text_xs()
                            .bg(p.raised)
                            .text_color(p.muted)
                            .child(n.to_string())
                    }))
                    .when_some(below, |d, n| {
                        let tip = trn!(n, "{n} person reports to {name}", "{n} people report to {name}", name = who.name);
                        d.tooltip(move |window, cx| {
                            gpui_kit::component::tooltip::Tooltip::new(tip.clone())
                                .build(window, cx)
                        })
                    }),
            );
        }
        row
    }
}

/// The name of `who` (id or address) when it is somewhere on the chart now, for the
/// loading page of the next one.
fn name_in(v: &OrgView, who: &str) -> Option<String> {
    let all = v.managers.iter().chain([&v.person]).chain(&v.peers).chain(&v.reports);
    all.into_iter()
        .find(|p| p.id == who || p.address.eq_ignore_ascii_case(who))
        .map(|p| p.name.clone())
        .filter(|n| !n.trim().is_empty())
}

/// How many report to `who`, when their own chart was seen before.
fn known_reports(cache: &OrgCache, who: &Person) -> Option<usize> {
    let same = |p: &Person| {
        (!who.id.is_empty() && p.id == who.id)
            || (!who.address.is_empty() && p.address.eq_ignore_ascii_case(&who.address))
    };
    cache
        .views
        .values()
        .find(|(_, v)| same(&v.person))
        .map(|(_, v)| v.reports.len())
}

#[cfg(test)]
mod chip_tests {
    use super::*;

    fn person(id: &str, address: &str) -> Person {
        Person {
            id: id.into(),
            address: address.into(),
            ..Person::default()
        }
    }

    #[test]
    fn reports_known_from_a_cached_chart() {
        let mut c = OrgCache::default();
        let view = OrgView {
            person: person("1", "Ann@x.nl"),
            reports: vec![person("2", ""), person("3", "")],
            ..OrgView::default()
        };
        c.views.insert("ann@x.nl".into(), (0, view));
        assert_eq!(known_reports(&c, &person("", "ann@x.nl")), Some(2));
        assert_eq!(known_reports(&c, &person("1", "")), Some(2));
        assert_eq!(known_reports(&c, &person("9", "bob@x.nl")), None);
        // empty id and address match nothing
        assert_eq!(known_reports(&c, &person("", "")), None);
    }
}

/// colleagues or reports shown at once; a team of a few hundred drew them all every frame
const CHIP_PAGE: usize = 24;

/// The first `shown` of a list (all of it when it is shorter).
fn page_of(list: &[Person], shown: usize) -> &[Person] {
    // 0 is "not set yet" (a chart read from disk): one page then
    &list[..list.len().min(shown.max(CHIP_PAGE))]
}

#[cfg(test)]
mod page_tests {
    use super::*;

    #[test]
    fn a_page_is_never_longer_than_the_list() {
        let list = vec![Person::default(); 30];
        assert_eq!(page_of(&list, CHIP_PAGE).len(), 24);
        assert_eq!(page_of(&list, 48).len(), 30);
        assert_eq!(page_of(&list[..5], CHIP_PAGE).len(), 5);
        assert_eq!(page_of(&list, 0).len(), 24);
    }
}

/// A soft shadow under a card of the org explorer. A dark theme needs a darker one,
/// else it is not seen at all on the dark page.
fn card_shadow(p: &Palette, strong: bool) -> Vec<gpui::BoxShadow> {
    let dark = p.bg.l < 0.5;
    let alpha = match (dark, strong) {
        (true, true) => 0.8,
        (true, false) => 0.65,
        (false, true) => 0.14,
        (false, false) => 0.08,
    };
    vec![
        gpui::BoxShadow {
            color: gpui::hsla(0., 0., 0., alpha),
            offset: gpui::point(px(0.), px(if strong { 4. } else { 2. })),
            blur_radius: px(match (dark, strong) {
                (_, true) => 16.,
                (true, false) => 12.,
                (false, false) => 8.,
            }),
            spread_radius: px(0.),
            inset: false,
        },
    ]
}
