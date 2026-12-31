// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Settings > Gateway > Connections: the statistics of the gateway, read over the
//! same signed-in connection as Test connection. Polled every few seconds, only
//! while the page is open; the demo shows made-up numbers.

use lang::tr;
use std::time::{Duration, Instant};

use gpui::Context;
use session::remote::stats::GatewayStats;
use session::remote::stats_view::Range;
use session::remote::{GatewayError, GatewayTarget};

use super::Section;
use crate::state::{Shell, View};

/// how often the open page asks the gateway (each ask is a password check there)
const POLL: Duration = Duration::from_secs(5);

/// What the section shows.
#[derive(Debug, Clone, Default)]
pub enum StatsView {
    #[default]
    Loading,
    /// no gateway saved yet
    NotSetUp,
    Ready(Box<GatewayStats>),
    /// the gateway does not answer
    Offline(String),
    /// wrong user or password, or locked
    AuthFailed(String),
    /// it answered, but said no (a older gateway, a other certificate)
    Refused(String),
}

#[derive(Default)]
pub struct GatewayStatsState {
    pub range: Range,
    pub view: StatsView,
    /// when the shown numbers came in
    pub fetched: Option<Instant>,
    /// bumps when the page opens, so a older poll loop stops
    generation: u64,
    /// --demo-open=gateway-stats-<kind>: which made-up state the demo shows
    pub demo_kind: Option<String>,
    /// the gateway the section shows (the last one opened), None: the default one
    pub gateway_id: Option<String>,
}

impl StatsView {
    pub fn of_error(e: GatewayError) -> Self {
        match e {
            GatewayError::Unreachable(..) => Self::Offline(e.to_string()),
            GatewayError::Denied | GatewayError::Locked(_) => Self::AuthFailed(e.to_string()),
            GatewayError::WrongCertificate(_) | GatewayError::Refused(_) => {
                Self::Refused(e.to_string())
            }
        }
    }
}

impl Shell {
    fn gateway_page_open(&self) -> bool {
        matches!(self.view, View::Settings(Section::Gateway))
    }

    /// The gateway the section is about: the one picked, else the default.
    pub(super) fn stats_gateway(&self) -> Option<&settings::Gateway> {
        let g = &self.settings.general;
        self.gateway_stats
            .gateway_id
            .as_deref()
            .and_then(|id| g.gateways.iter().find(|x| x.id == id))
            .or_else(|| g.default_gateway())
    }

    /// That gateway without its password (that one comes from the keyring off the ui
    /// thread) and its id, or None when it is not filled in.
    fn saved_gateway(&self) -> Option<(GatewayTarget, String)> {
        let g = self.stats_gateway()?;
        (!g.address.is_empty()).then(|| {
            let target = GatewayTarget {
                address: g.address.clone(),
                fingerprint: g.fingerprint.clone(),
                user: g.user.clone(),
                password: session::Secret::new(String::new()),
                client: String::new(),
                account: String::new(),
            };
            (target, g.id.clone())
        })
    }

    /// The page opened: start asking, the loop ends when the page closes.
    pub(super) fn start_gateway_stats(&mut self, cx: &mut Context<Self>) {
        let st = &mut self.gateway_stats;
        st.generation += 1;
        let generation = st.generation;
        if self.demo {
            st.view = super::gateway_demo::view(st.demo_kind.as_deref());
            st.fetched = Some(Instant::now());
            return;
        }
        st.view = StatsView::Loading;
        let rt = self.rt.clone();
        cx.spawn(async move |this, cx| {
            loop {
                let target = this.update(cx, |s, _| {
                    let current = s.gateway_page_open() && s.gateway_stats.generation == generation;
                    current.then(|| s.saved_gateway())
                });
                let target = match target {
                    Ok(Some(t)) => t,
                    // page closed, a newer loop, or the window is gone
                    _ => return,
                };
                let view = match target {
                    None => StatsView::NotSetUp,
                    Some((mut t, id)) => {
                        let task = rt.spawn(async move {
                            let pw = tokio::task::spawn_blocking(move || {
                                crate::gateway::password_of(&id)
                            })
                            .await
                            .ok()
                            .flatten()
                            .unwrap_or_default();
                            t.password = session::Secret::new(pw);
                            session::remote::fetch_stats(&t).await
                        });
                        match task.await {
                            Ok(Ok(s)) => StatsView::Ready(Box::new(s)),
                            Ok(Err(e)) => StatsView::of_error(e),
                            Err(e) => StatsView::Offline(tr!("The request stopped: {e}", e = e)),
                        }
                    }
                };
                let stop = this.update(cx, |s, cx| {
                    if s.gateway_stats.generation != generation {
                        return true;
                    }
                    if matches!(view, StatsView::Ready(_)) {
                        s.gateway_stats.fetched = Some(Instant::now());
                    }
                    s.gateway_stats.view = view;
                    cx.notify();
                    false
                });
                if stop.unwrap_or(true) {
                    return;
                }
                cx.background_executor().timer(POLL).await;
            }
        })
        .detach();
    }

    pub(super) fn set_gateway_range(&mut self, range: Range, cx: &mut Context<Self>) {
        self.gateway_stats.range = range;
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn errors_go_to_the_right_state() {
        let off = StatsView::of_error(GatewayError::Unreachable("a:1".into(), "x".into()));
        assert!(matches!(off, StatsView::Offline(_)));
        assert!(matches!(
            StatsView::of_error(GatewayError::Denied),
            StatsView::AuthFailed(_)
        ));
        assert!(matches!(
            StatsView::of_error(GatewayError::Locked(3)),
            StatsView::AuthFailed(_)
        ));
        let old = StatsView::of_error(GatewayError::Refused("old".into()));
        assert!(matches!(old, StatsView::Refused(_)));
    }
}
