// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Settings > AI assistants: the AI assistants. Command line agents that are installed, and
//! chat apis (Ollama, OpenAI, OpenRouter, Grok, Gemini, any OpenAI-compatible server, Anthropic).
//! An api key goes to the system keyring, never in settings.json.

use lang::{tr, trn};
use gpui_kit::assets::IconName;
use agents::{AgentBackend, AgentProfile};
use gpui::{
    AppContext as _, Context, Div, Entity, ParentElement, SharedString,
    StatefulInteractiveElement as _, Styled, Window, div, prelude::FluentBuilder as _,
};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::{Disableable as _, Sizable as _, h_flex, v_flex};

use crate::state::Shell;
use crate::theme::Palette;

pub struct ProfileForm {
    /// None for a new one
    pub id: Option<String>,
    pub base: AgentProfile,
    pub name: Entity<InputState>,
    pub url: Entity<InputState>,
    pub model: Entity<InputState>,
    pub key: Entity<InputState>,
    pub models: Vec<String>,
    /// the families in that list, for "Newest <family>"
    pub families: Vec<String>,
    pub error: Option<String>,
}

/// a menu label and the profile it starts from
type Preset = (&'static str, fn() -> AgentProfile);

/// The icon of each preset, in the same order as `presets`. No brand logos in the icon
/// set, so a icon that says what kind of thing it is (own computer, cloud, server)
const PRESET_ICONS: [IconName; 7] = [
    IconName::Laptop,
    IconName::Sparkles,
    IconName::Router,
    IconName::Zap,
    IconName::Gem,
    IconName::Server,
    IconName::Asterisk,
];

fn presets() -> Vec<Preset> {
    vec![
        (tr!("Ollama (on this computer)"), AgentProfile::ollama),
        ("OpenAI", AgentProfile::openai),
        ("OpenRouter", AgentProfile::openrouter),
        ("Grok (xAI)", AgentProfile::grok),
        ("Gemini (Google)", AgentProfile::gemini),
        ("OpenAI-compatible server", AgentProfile::openai_compatible),
        ("Anthropic", AgentProfile::anthropic),
    ]
}

impl Shell {
    pub(crate) fn open_profile_form(
        &mut self,
        base: AgentProfile,
        id: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (url, model) = match &base.backend {
            AgentBackend::OpenAi {
                base_url, model, ..
            } => (base_url.clone(), model.clone()),
            AgentBackend::Anthropic {
                model, base_url, ..
            } => (base_url.clone(), model.clone()),
            AgentBackend::Command => (String::new(), base.model.clone()),
        };
        let mut field = |hint: &str, v: String| {
            let hint = hint.to_owned();
            cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder(hint)
                    .default_value(v)
            })
        };
        let has_key = id
            .as_ref()
            .is_some_and(|i| vault::secret_get(&super::key_name(i)).is_some());
        // a local server (ollama) needs no key, a list from it costs nothing
        let local = matches!(&base.backend, AgentBackend::OpenAi { base_url, .. }
            if base_url.starts_with("http://") && !agents::is_plain_http_remote(base_url));
        // a agent that can tell its models: ask it at once too (only its own list
        // command, nothing of a mail goes along)
        let fetch = if base.is_command() {
            agents::can_list_models(&base)
        } else {
            has_key || local
        };
        let anthropic = matches!(base.backend, AgentBackend::Anthropic { .. });
        let form = ProfileForm {
            name: field(tr!("Name"), base.name.clone()),
            url: field(
                if anthropic {
                    tr!("Empty: the official server")
                } else {
                    tr!("Server address, like http://127.0.0.1:11434/v1")
                },
                url,
            ),
            model: field(
                if base.is_command() {
                    tr!("Empty: the default of the agent, that follows its updates")
                } else {
                    tr!("A model, or newest:<family>")
                },
                model,
            ),
            key: field(
                if has_key {
                    tr!("A key is stored, leave empty to keep it")
                } else if local {
                    tr!("API key (a local server mostly needs none)")
                } else {
                    tr!("API key")
                },
                String::new(),
            ),
            id,
            base,
            models: Vec::new(),
            families: Vec::new(),
            error: None,
        };
        // a api key is a secret too, hidden till the eye is clicked
        form.key.update(cx, |s, cx| s.set_masked(true, window, cx));
        self.ai.form = Some(form);
        // the list at once, so the Newest families are there without a extra click
        if fetch {
            self.load_models(cx);
        }
        cx.notify();
    }

    fn save_profile(&mut self, cx: &mut Context<Self>) {
        let Some(f) = self.ai.form.as_ref() else {
            return;
        };
        let read = |e: &Entity<InputState>| e.read(cx).value().trim().to_owned();
        let (name, url, model, key) = (read(&f.name), read(&f.url), read(&f.model), read(&f.key));
        let fail = |s: &mut Shell, msg: &str, cx: &mut Context<Shell>| {
            if let Some(f) = s.ai.form.as_mut() {
                f.error = Some(msg.into());
            }
            cx.notify();
        };
        if name.is_empty() || name.len() > 64 {
            return fail(self, tr!("Give it a short name"), cx);
        }
        let mut p = f.base.clone();
        p.name = name;
        // a key over plain http to another machine can be read on the way
        // (by host, the old prefix check let http://127.0.0.1.evil.com through)
        let url_ok = |u: &str| agents::usable_url(u).is_ok();
        match &mut p.backend {
            AgentBackend::OpenAi {
                base_url, model: m, ..
            } => {
                if !url_ok(&url) {
                    return fail(
                        self,
                        tr!("The address must be https, or http on this computer"),
                        cx,
                    );
                }
                *base_url = url;
                *m = model;
            }
            AgentBackend::Anthropic {
                model: m, base_url, ..
            } => {
                // empty is fine: the official server
                if !url.is_empty() && !url_ok(&url) {
                    return fail(
                        self,
                        tr!("The address must be https, or http on this computer"),
                        cx,
                    );
                }
                *base_url = url;
                *m = model;
            }
            AgentBackend::Command => {
                // it goes on the command line of the agent, so only a plain name
                // newest: is only for a api, a agent picks its newest self (Automatic)
                if !model.is_empty()
                    && (!agents::valid_model(&model) || agents::newest::family_setting(&model).is_some())
                {
                    return fail(self, tr!("Not a valid model name"), cx);
                }
                p.model = model;
            }
        }
        let id = match &f.id {
            Some(id) => id.clone(),
            None => {
                // a free id, the preset name with a number when it is taken
                let taken = |i: &str| self.settings.agents.profiles.iter().any(|q| q.id == i);
                let mut id = p.id.clone();
                let mut n = 2;
                while taken(&id) {
                    id = format!("{}-{n}", p.id);
                    n += 1;
                }
                // the key of a deleted one can still be in the keyring under this id, the new
                // one would get it. Asked once, a locked keyring can't tell: then the time,
                // no older one had that
                if !p.is_command() && !vault::secret_absent(&super::key_name(&id)) {
                    id = format!("{}-{}", p.id, chrono::Utc::now().timestamp_millis());
                }
                id
            }
        };
        p.id = id.clone();
        if !key.is_empty()
            && let Err(e) = vault::secret_set(&super::key_name(&id), &key)
        {
            return fail(
                self,
                &tr!("The key can not be kept, no system keyring: {e}", e = e),
                cx,
            );
        }
        self.ai.form = None;
        self.update_settings(
            move |s| {
                match s.agents.profiles.iter().position(|q| q.id == id) {
                    Some(i) => s.agents.profiles[i] = p,
                    None => s.agents.profiles.push(p),
                }
                if s.agents.chosen.is_none() {
                    s.agents.chosen = Some(id);
                }
            },
            cx,
        );
    }

    fn find_agents(&mut self, cx: &mut Context<Self>) {
        let hits = agents::scan_clis();
        let mut added = 0;
        let existing = self.settings.agents.profiles.clone();
        let new: Vec<AgentProfile> = hits
            .into_iter()
            .map(|h| h.profile)
            .filter(|p| !agents::already_installed(&existing, p))
            .collect();
        added += new.len();
        if !new.is_empty() {
            self.update_settings(
                move |s| {
                    for p in new {
                        if s.agents.chosen.is_none() {
                            s.agents.chosen = Some(p.id.clone());
                        }
                        s.agents.profiles.push(p);
                    }
                },
                cx,
            );
        }
        self.notice = Some(if added == 0 {
            tr!("No new command line agents found").into()
        } else {
            tr!("{added} agents added", added = added)
        });
        cx.notify();
    }

    fn test_profile(&mut self, p: AgentProfile, cx: &mut Context<Self>) {
        if !self.settings.agents.enabled {
            return;
        }
        let id = p.id.clone();
        // one test per assistant at a time, a second click does nothing
        if !self.ai.testing.insert(id.clone()) {
            return;
        }
        let p = super::with_key(p);
        // shown at once, a test that hangs ends after a while with a clear message
        self.ai.tested.insert(id.clone(), Ok(tr!("testing: asks the model to say OK").into()));
        cx.notify();
        // a real question with its own model, it ends by itself after a while
        let job = self.rt.spawn(agents::assist::test_profile(p));
        cx.spawn(async move |this, cx| {
            let out = job.await.unwrap_or_else(|e| Err(e.to_string()));
            let _ = this.update(cx, |s, cx| {
                s.ai.testing.remove(&id);
                s.ai.tested.insert(id, out);
                cx.notify();
            });
        })
        .detach();
    }

    fn load_models(&mut self, cx: &mut Context<Self>) {
        let Some(f) = self.ai.form.as_ref() else {
            return;
        };
        let read = |e: &Entity<InputState>| e.read(cx).value().trim().to_owned();
        let mut p = f.base.clone();
        if let AgentBackend::OpenAi { base_url, .. } | AgentBackend::Anthropic { base_url, .. } =
            &mut p.backend
        {
            *base_url = read(&f.url);
        }
        let key = read(&f.key);
        let p = if key.is_empty() {
            f.id.clone()
                .map_or(p.clone(), |id| super::with_key(AgentProfile { id, ..p }))
        } else {
            match &mut p.backend {
                AgentBackend::OpenAi { api_key, .. } | AgentBackend::Anthropic { api_key, .. } => {
                    *api_key = key
                }
                AgentBackend::Command => {}
            }
            p
        };
        // the answer only goes in the same form, not in one opened later
        let asked = (f.id.clone(), f.base.id.clone());
        // a cli without list command gets the ids of a saved api profile of its vendor
        let api = agents::cli_uses_api_ids(&p)
            .then(|| {
                self.settings
                    .agents
                    .profiles
                    .iter()
                    .find(|q| matches!(q.backend, AgentBackend::Anthropic { .. }))
                    .cloned()
                    .map(super::with_key)
            })
            .flatten();
        let job = self.rt.spawn(async move {
            if p.is_command() {
                // the agent self tells its models, it has no families
                agents::list_cli_models(&p, api.as_ref()).await.map(|m| (m, Vec::new()))
            } else {
                agents::list_models_and_families(&p).await
            }
        });
        cx.spawn(async move |this, cx| {
            let out = job.await.unwrap_or_else(|e| Err(e.to_string()));
            let _ = this.update(cx, |s, cx| {
                if let Some(f) = s.ai.form.as_mut()
                    && (f.id.clone(), f.base.id.clone()) == asked
                {
                    match out {
                        Ok((list, families)) => {
                            f.models = list;
                            f.families = families;
                            f.error = None;
                        }
                        Err(e) => f.error = Some(tr!("No models: {e}", e = e)),
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn page_agents(&self, p: &Palette, cx: &mut Context<Self>) -> Div {
        let a = &self.settings.agents;
        let switch = self.toggle(
            "ai-enabled",
            tr!("AI features"),
            Some(tr!("The AI button, the AI panel and the AI tasks in mail, new mail and calendar")),
            a.enabled,
            |s| s.agents.enabled = !s.agents.enabled,
            p,
            cx,
        );
        // off: only the switch, the rest folded away (nothing to test or start then)
        if !a.enabled {
            return v_flex()
                .gap_2()
                .child(crate::ui::heading(tr!("AI assistants"), p))
                .child(switch)
                .child(crate::ui::caption(
                    tr!("AI is off. No assistant is started and no mail text goes anywhere. Turn it on to set up assistants."),
                    p,
                ));
        }
        let this = cx.entity().downgrade();
        let add = Button::new("ai-add")
            .label(tr!("Add assistant"))
            .small()
            .primary()
            .dropdown_caret(true)
            .dropdown_menu(move |menu, _, _| {
                // a preset without its icon (one added later) gets the plain server one
                let icons = PRESET_ICONS.into_iter().chain(std::iter::repeat(IconName::Server));
                presets().into_iter().zip(icons).fold(menu, |m, ((label, make), icon)| {
                    let t = this.clone();
                    m.item(PopupMenuItem::new(label).icon(icon).on_click(move |_, window, cx| {
                        let _ = t.update(cx, |s, cx| s.open_profile_form(make(), None, window, cx));
                    }))
                })
            });
        let mut page = v_flex()
            .gap_2()
            .child(crate::ui::heading(tr!("AI assistants"), p))
            .child(switch)
            .child(crate::ui::caption(
                tr!("The AI panel next to a mail uses the chosen one. Mail text only goes to it after you said yes once per session."),
                p,
            ))
            .child(
                h_flex()
                    .gap_2()
                    .child(add)
                    .child(
                        Button::new("ai-find")
                            .outline()
                            .label(tr!("Find installed agents"))
                            .small()
                            .tooltip(tr!("Look for command line agents on this computer"))
                            .on_click(cx.listener(|this, _, _, cx| this.find_agents(cx))),
                    ),
            );
        // a new one gets its form on top, a edit opens right under its own row, on
        // top it looked like the wrong assistant was edited
        let editing = |id: &str| self.ai.form.as_ref().is_some_and(|f| f.id.as_deref() == Some(id));
        if let Some(f) = &self.ai.form
            && !a.profiles.iter().any(|q| editing(&q.id))
        {
            page = page.child(self.profile_form(f, p, cx));
        }
        if a.profiles.is_empty() {
            page = page.child(crate::ui::caption(tr!("No assistants yet."), p));
        }
        for (i, prof) in a.profiles.iter().enumerate() {
            let chosen = a.chosen.as_deref() == Some(prof.id.as_str());
            let busy = self.ai.testing.contains(&prof.id);
            let (use_id, del_id, test_p, edit_p) =
                (prof.id.clone(), prof.id.clone(), prof.clone(), prof.clone());
            let tested = self.ai.tested.get(&prof.id).map(|r| match r {
                Ok(t) => (
                    tr!("works: {text}", text = t.chars().take(60).collect::<String>()),
                    p.muted,
                ),
                Err(e) => (
                    tr!("failed: {text}", text = e.chars().take(120).collect::<String>()),
                    p.danger,
                ),
            });
            page = page.child(
                h_flex()
                    .gap_3()
                    .p_3()
                    .border_1()
                    .border_color(if chosen { p.accent } else { p.border })
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .child(
                                div()
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .child(SharedString::from(prof.name.clone())),
                            )
                            .child(crate::ui::caption(prof.backend_label(), p))
                            .children(tested.map(|(t, c)| div().text_xs().text_color(c).child(t))),
                    )
                    .when(!chosen, |d| {
                        d.child(
                            Button::new(("ai-use", i))
                                .label(tr!("Use"))
                                .small()
                                .ghost()
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    let id = use_id.clone();
                                    this.update_settings(move |s| s.agents.chosen = Some(id), cx)
                                })),
                        )
                    })
                    .when(chosen, |d| {
                        d.child(div().text_sm().text_color(p.accent).child(tr!("In use")))
                    })
                    .when(busy, |d| {
                        d.child(
                            gpui_kit::component::spinner::Spinner::new()
                                .icon(IconName::Settings)
                                .color(p.accent)
                                .small(),
                        )
                    })
                    .child(
                        Button::new(("ai-test", i))
                            .label(tr!("Test"))
                            .small()
                            .ghost()
                            .disabled(busy)
                            .tooltip(tr!("Asks this assistant to say OK with its own model (costs a few tokens)"))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.test_profile(test_p.clone(), cx)
                            })),
                    )
                    // a command line agent only when we know its model switch
                    .when(!prof.is_command() || prof.model_flag().is_some(), |d| {
                        d.child(
                            Button::new(("ai-edit", i))
                                .label(tr!("Edit"))
                                .small()
                                .ghost()
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    let id = edit_p.id.clone();
                                    this.open_profile_form(edit_p.clone(), Some(id), window, cx)
                                })),
                        )
                    })
                    .child(
                        Button::new(("ai-del", i))
                            .label(tr!("Delete"))
                            .small()
                            .danger().outline()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                let id = del_id.clone();
                                if !vault::secret_remove(&super::key_name(&id)) {
                                    this.notice = Some(tr!("Its key is still in the system keyring, that could not be opened. Remove it there").into());
                                }
                                this.update_settings(
                                    move |s| {
                                        s.agents.profiles.retain(|q| q.id != id);
                                        if s.agents.chosen.as_deref() == Some(id.as_str()) {
                                            s.agents.chosen =
                                                s.agents.profiles.first().map(|q| q.id.clone());
                                        }
                                    },
                                    cx,
                                )
                            })),
                    ),
            );
            if let Some(f) = &self.ai.form
                && editing(&prof.id)
            {
                page = page.child(self.profile_form(f, p, cx));
            }
        }
        // the list of assistants comes right under Add assistant, the general
        // choices after it. Before people clicked Add and found them far down
        page = page
            .child({
                // where the AI panel of a mail is
                let now = a.panel.clone();
                let chip = |id: &'static str, label: &'static str, value: &'static str, cx: &mut Context<Self>| {
                    crate::ui::segment(id, label, p, now == value).on_click(cx.listener(move |this, _, _, cx| {
                        this.update_settings(move |s| s.agents.panel = value.into(), cx)
                    }))
                };
                // stacked: the text gets the full width, the choices under it
                v_flex()
                    .gap_2()
                    .py_3()
                    .border_b_1()
                    .border_color(p.border)
                    .child(div().text_color(p.text).child(tr!("AI panel")))
                    .child(
                        div()
                            .text_sm()
                            .text_color(p.muted)
                            .child(tr!("Next to an open mail or meeting: after the AI button, always there, or floating")),
                    )
                    .child(
                        h_flex()
                            .gap_1()
                            .child(chip("ai-pos-button", tr!("With the button"), "button", cx))
                            .child(chip("ai-pos-right", tr!("Always right"), "right", cx))
                            .child(chip("ai-pos-bottom", tr!("Always bottom"), "bottom", cx))
                            .child(chip("ai-pos-float", tr!("Floating"), "floating", cx)),
                    )
            })
            .children(self.ai.instructions.as_ref().map(|area| {
                v_flex()
                    .gap_2()
                    .py_3()
                    .border_b_1()
                    .border_color(p.border)
                    .child(div().text_color(p.text).child(tr!("Your instructions")))
                    .child(div().text_sm().text_color(p.muted).child(
                        tr!("Added to every question, in the mail and in the new mail window"),
                    ))
                    .child(gpui_kit::component::input::Textarea::new(area))
                    .child(
                        h_flex().justify_end().child(
                            Button::new("ai-own-save")
                                .label(tr!("Save instructions"))
                                .small()
                                .primary()
                                .on_click(cx.listener(|this, _, _, cx| this.save_ai_instructions(cx))),
                        ),
                    )
            }))
            .child(self.translate_settings(p, cx));
        page
    }

    fn profile_form(&self, f: &ProfileForm, p: &Palette, cx: &mut Context<Self>) -> Div {
        let label = |t: &'static str| div().text_xs().text_color(p.muted).child(t);
        let is_openai = matches!(f.base.backend, AgentBackend::OpenAi { .. });
        let is_cmd = f.base.is_command();
        let model_input = f.model.clone();
        let models = f.models.clone();
        // the families come from the list of the server, nothing fixed in here: a
        // new model or family of a provider shows up without a new kopermail
        let families = f.families.clone();
        let choice_input = f.model.clone();
        let can_list = agents::can_list_models(&f.base);
        // what is in the field now, that one gets a check mark in the menus
        let now = f.model.read(cx).value().trim().to_owned();
        let now_pick = now.clone();
        v_flex()
            .gap_2()
            .p_4()
            .border_1()
            .border_color(p.accent)
            .child(
                div()
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .child(if f.id.is_some() {
                        tr!("Edit assistant")
                    } else {
                        tr!("New assistant")
                    }),
            )
            .child(label(tr!("Name")))
            .child(Input::new(&f.name).small())
            .when(is_openai, |d| {
                d.child(label(tr!("Server address")))
                    .child(Input::new(&f.url).small())
            })
            .when(
                matches!(f.base.backend, AgentBackend::Anthropic { .. }),
                |d| {
                    // only for a gateway or proxy in front of it, empty is the normal case
                    d.child(label(tr!("Server address (empty: the official one)")))
                        .child(Input::new(&f.url).small())
                },
            )
            .when(!is_cmd, |d| {
                d.child(label(tr!("API key")))
                    .child(Input::new(&f.key).small().mask_toggle())
            })
            .child(label(if is_cmd {
                tr!("Model (empty: the default of the agent, that follows its updates)")
            } else {
                tr!("Model (newest:<family> follows new releases by itself)")
            }))
            .child(
                h_flex()
                    .gap_2()
                    .child(div().flex_1().child(Input::new(&f.model).small()))
                    // a agent: back to its own default with one click
                    .when(is_cmd, |d| {
                        let input = choice_input.clone();
                        d.child(
                            Button::new("ai-model-default")
                                .outline()
                                .label(tr!("Use default"))
                                .small()
                                .tooltip(tr!("Empty the model: the agent takes its own default, that follows its updates"))
                                .on_click(move |_, window, cx| {
                                    input.update(cx, |s, cx| s.set_value("", window, cx));
                                }),
                        )
                    })
                    // a api: newest of each family the server has, nothing fixed here
                    .when(!is_cmd && !families.is_empty(), |d| {
                        d.child(
                            Button::new("ai-model-family")
                                .outline()
                                .label(tr!("Newest of a family"))
                                .small()
                                .dropdown_caret(true)
                                .dropdown_menu(move |menu, _, _| {
                                    families.iter().take(200).fold(
                                        menu.max_h(gpui::px(360.)).scrollable(true),
                                        |m, fam| {
                                            let input = choice_input.clone();
                                            let value = format!("{}{fam}", agents::newest::NEWEST);
                                            // newest:claude-sonnet and the family sonnet are one
                                            let same = agents::newest::family_setting(&now)
                                                .is_some_and(|f| agents::newest::same_family(f, fam));
                                            let mark = if same { "✓ " } else { "" };
                                            m.item(PopupMenuItem::new(format!("{mark}{}", tr!("Newest {family}", family = fam))).on_click(
                                                move |_, window, cx| {
                                                    let v = value.clone();
                                                    input.update(cx, |s, cx| s.set_value(v, window, cx));
                                                },
                                            ))
                                        },
                                    )
                                }),
                        )
                    })
                    .when(!is_cmd || can_list, |d| {
                        d.child(
                            Button::new("ai-models")
                                .outline()
                                .label(tr!("Load models"))
                                .small()
                                .tooltip(if is_cmd {
                                    tr!("Ask the agent which models it has")
                                } else {
                                    tr!("Ask the server which models it has")
                                })
                                .on_click(cx.listener(|this, _, _, cx| this.load_models(cx))),
                        )
                    })
                    .when(!models.is_empty(), |d| {
                        let now = now_pick.clone();
                        d.child(
                            Button::new("ai-model-pick")
                                .outline()
                                .label(trn!(models.len(), "{n} model", "{n} models"))
                                .small()
                                .dropdown_caret(true)
                                .dropdown_menu(move |menu, _, _| {
                                    models.iter().take(200).fold(
                                        menu.max_h(gpui::px(360.)).scrollable(true),
                                        |m, name| {
                                            let (input, name) = (model_input.clone(), name.clone());
                                            let mark = if name == now { "✓ " } else { "" };
                                            m.item(PopupMenuItem::new(format!("{mark}{name}")).on_click(
                                                move |_, window, cx| {
                                                    input.update(cx, |s, cx| {
                                                        s.set_value(name.clone(), window, cx)
                                                    });
                                                },
                                            ))
                                        },
                                    )
                                }),
                        )
                    }),
            )
            .children(
                f.error
                    .clone()
                    .map(|e| div().text_sm().text_color(p.danger).child(e)),
            )
            .child(
                h_flex()
                    .gap_2()
                    .justify_end()
                    .child(
                        Button::new("ai-cancel")
                            .label(tr!("Cancel"))
                            .small()
                            .outline()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.ai.form = None;
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("ai-save")
                            .label(tr!("Save"))
                            .small()
                            .primary()
                            .on_click(cx.listener(|this, _, _, cx| this.save_profile(cx))),
                    ),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_preset_has_its_icon() {
        assert_eq!(PRESET_ICONS.len(), presets().len());
    }
}
