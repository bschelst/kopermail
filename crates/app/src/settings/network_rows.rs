// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Settings > General: "Start Kopermail when you sign in" and the proxy.

use lang::tk;
use lang::tr;
use gpui::{Context, Div, ParentElement as _, Stateful, Styled as _, div, prelude::*};
use gpui_kit::component::Sizable as _;
use gpui_kit::component::button::Button;
use settings::ProxyMode;

use crate::state::Shell;
use crate::theme::Palette;
use crate::ui;

/// Time the user has to answer the portal dialog for the start at sign in.
#[cfg(target_os = "linux")]
const PORTAL_WAIT: std::time::Duration = std::time::Duration::from_secs(120);

/// True while a portal request for the start at sign in is open.
#[cfg(target_os = "linux")]
static PORTAL_BUSY: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Frees PORTAL_BUSY when the request ends, how it ends does not matter.
#[cfg(target_os = "linux")]
struct PortalBusy;

#[cfg(target_os = "linux")]
impl Drop for PortalBusy {
    fn drop(&mut self) {
        PORTAL_BUSY.store(false, std::sync::atomic::Ordering::Release);
    }
}

/// The browser of a Microsoft 365 / Outlook.com account keeps the proxy it started with.
pub(crate) const PROXY_RESTART: &str =
    tk!("Restart Kopermail to use the new proxy for Microsoft 365 / Outlook.com accounts");

impl Shell {
    /// The switch shows the entry on disk, not a saved setting: removed by hand is off.
    pub(super) fn autostart_row(&self, p: &Palette, cx: &mut Context<Self>) -> Stateful<Div> {
        let on = crate::autostart::is_on();
        let flatpak = crate::autostart::in_flatpak();
        let help = if flatpak {
            tr!("Kopermail opens by itself when you sign in to this computer. Your desktop can \
             ask to allow it first.")
        } else {
            tr!("Kopermail opens by itself when you sign in to this computer")
        };
        ui::toggle_row(
            "autostart",
            tr!("Start Kopermail when you sign in"),
            Some(help),
            on,
            p,
        )
        .on_click(cx.listener(move |this, _, _, cx| {
            // the demo keeps its hands off the real computer
            if this.demo {
                this.notice = Some(tr!("Not in the demo").into());
            } else if flatpak {
                #[cfg(target_os = "linux")]
                this.autostart_over_portal(!on, cx);
            } else if let Err(e) = crate::autostart::set(!on) {
                tracing::warn!("autostart: {e:#}");
                this.notice = Some(tr!("Could not change the start at sign in: {e}", e = format!("{:#}", e)));
            }
            cx.notify();
        }))
    }

    /// In a flatpak the Background portal does it, it can ask the user first.
    #[cfg(target_os = "linux")]
    fn autostart_over_portal(&mut self, on: bool, cx: &mut Context<Self>) {
        use std::sync::atomic::Ordering;
        const ELSE: &str = tk!("Use your desktop's startup settings to start Kopermail at sign in.");
        // a second click while the portal dialog is still open does nothing
        if PORTAL_BUSY.swap(true, Ordering::AcqRel) {
            return;
        }
        // the guard moves in the task and frees the flag also on a panic or timeout
        let busy = PortalBusy;
        let job = self.rt.spawn(async move {
            let _busy = busy;
            tokio::time::timeout(PORTAL_WAIT, crate::autostart::portal::set(on)).await
        });
        cx.spawn(async move |this, cx| {
            let msg = match job.await {
                Ok(Ok(Ok(now))) if now == on => None,
                Ok(Ok(Ok(_))) => Some(tr!("Your desktop did not allow it. {hint}", hint = lang::text(ELSE))),
                Ok(Ok(Err(e))) => {
                    tracing::warn!("autostart portal: {e:#}");
                    Some(tr!("Could not change the start at sign in. {hint}", hint = lang::text(ELSE)))
                }
                Ok(Err(_)) => {
                    tracing::warn!("autostart portal: no answer in {PORTAL_WAIT:?}");
                    Some(tr!("Your desktop did not answer in time. {hint}", hint = lang::text(ELSE)))
                }
                Err(e) => {
                    tracing::warn!("autostart portal crashed: {e}");
                    Some(tr!("Could not change the start at sign in. {hint}", hint = lang::text(ELSE)))
                }
            };
            let _ = this.update(cx, |s, cx| {
                if msg.is_some() {
                    s.notice = msg;
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn proxy_rows(&self, p: &Palette, cx: &mut Context<Self>) -> Div {
        let g = &self.settings.general;
        let mode = g.proxy_mode;
        let choices = [
            (ProxyMode::System, tr!("System proxy")),
            (ProxyMode::Off, tr!("No proxy")),
            (ProxyMode::Manual, tr!("Manual")),
        ];
        let segments = choices.into_iter().enumerate().fold(
            div().flex().flex_wrap().gap_1(),
            |row, (i, (m, label))| {
                row.child(
                    ui::segment(("proxy-mode", i), label, p, mode == m).on_click(cx.listener(
                        move |this, _, window, cx| match m {
                            // manual first asks the address, it only turns on with a good one
                            ProxyMode::Manual => this.ask_proxy_url(window, cx),
                            _ => this.update_settings(move |s| s.general.proxy_mode = m, cx),
                        },
                    )),
                )
            },
        );
        let desc = tr!("For updates, dictionaries, calendars and contacts (CalDAV/CardDAV), \
                    Gmail sign in, key lookup, assistants and the sign-in browser. Remote \
                    pictures only use a manual proxy, with System proxy they load directly. Imap, pop3 and smtp only go over a socks5 proxy, with a http \
                    proxy they connect directly. Restart Kopermail to use the new proxy for \
                    Microsoft 365 / Outlook.com accounts.");
        let col = div()
            .flex()
            .flex_col()
            .child(ui::row(tr!("Proxy"), Some(desc), segments, p));
        if mode != ProxyMode::Manual {
            return col;
        }
        col.child(ui::row(
            tr!("Proxy address"),
            Some(g.proxy_url.as_str()),
            Button::new("proxy-url-edit")
                .label(tr!("Change..."))
                .small()
                .outline()
                .on_click(cx.listener(|this, _, window, cx| this.ask_proxy_url(window, cx))),
            p,
        ))
    }

    fn ask_proxy_url(&mut self, window: &mut gpui::Window, cx: &mut Context<Self>) {
        let now = self.settings.general.proxy_url.clone();
        self.ask_text(
            tr!("Proxy"),
            tr!("http://, https:// or socks5:// with host and port, like in the field. No user name or password."),
            "socks5://127.0.0.1:1080",
            tr!("Use proxy"),
            |s, text, cx| match netproxy::parse(&text) {
                Ok(u) => {
                    let url = u.text();
                    let before = s.settings.general.proxy();
                    s.update_settings(
                        move |st| {
                            st.general.proxy_mode = ProxyMode::Manual;
                            st.general.proxy_url = url;
                        },
                        cx,
                    );
                    // a real change has the restart notice already
                    if s.settings.general.proxy() == before {
                        s.notice = Some(tr!("Proxy saved").into());
                    }
                }
                Err(why) => s.notice = Some(tr!("Proxy not changed: {why}", why = why)),
            },
            window,
            cx,
        );
        // a bad address keeps the dialog open with the reason, the typed text stays
        self.check_dialog(|t| {
            netproxy::parse(t)
                .map(|_| ())
                .map_err(|why| tr!("Not a proxy address: {why}", why = why))
        });
        if !now.is_empty() {
            self.prefill_dialog(now, window, cx);
        }
    }
}
