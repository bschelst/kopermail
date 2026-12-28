// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Sign in through the real Outlook web page in a browser with its own profile,
//! and keep the bearer tokens that page uses. Tokens stay in memory only.

mod backoff;
mod browser;
mod cdp;
mod egress;
mod elevated;
mod filter;
mod host;
mod launch;
mod leftovers;
mod msal_key;
mod page;
mod park;
mod sign_in_mark;
mod stale;
mod forget_profile;
pub mod remote;
mod render;
mod render_profile;
mod tokens;

pub use backoff::Backoff;
pub use stale::end_browsers_on;
pub use forget_profile::{remove_account_folder, remove_profile};
pub use render_profile::sweep_stale as sweep_render_profiles;
pub use browser::{
    CommandReceiver, Responder, SessionConfig, SessionEvent, SessionHandle, handle, is_hang, run,
    sign_in_timed_out,
};
pub use egress::PictureProxy;
pub use elevated::is_elevated;
pub use filter::{is_login_host, is_outlook_host, redact_path};
pub use launch::{
    BrowserKind, HandedOff, Launched, PipeEnds, find_browser, find_browser_kind, find_browsers,
    launch_session, yield_profiles,
};
pub use page::{Chunk, FetchRequest, FetchResponse, GRAPH, ImageBody, LOKI, MAX_PIECE_CHARS, Method, Piece, owa_path};
pub use render::{
    MIN_WIDTH as RENDER_MIN_WIDTH,
    DARK_PAGE,
    LinkBox, MAX_HEIGHT, PictureBox, QUICK_FROM, RenderOptions, RenderedMail, Renderer, TextBox, wants_remote,
};
pub use tokens::{Secret, TokenCache, scope_of};

pub const START_URL: &str = "https://outlook.office.com/mail/";
/// outlook for a personal microsoft account (outlook.com, hotmail, live)
/// nlp=1 ("no landing page"): straight to the sign-in, else microsoft first shows a
/// page about outlook (www.microsoft.com) with its own Sign in button
pub const PERSONAL_START_URL: &str = "https://outlook.live.com/owa/?nlp=1";

/// An address of a personal microsoft account (outlook.com, hotmail, live, msn): its
/// mail is on outlook.live.com, not on the work one.
pub fn is_personal_address(address: &str) -> bool {
    let Some((_, domain)) = address.trim().rsplit_once('@') else {
        return false;
    };
    let d = domain.to_ascii_lowercase();
    let base = d.split('.').next().unwrap_or_default();
    matches!(base, "outlook" | "hotmail" | "live" | "msn" | "passport")
        && d.split('.').count() <= 3
        && !d.ends_with(".onmicrosoft.com")
}

#[cfg(test)]
mod personal_tests {
    use super::is_personal_address;

    #[test]
    fn personal_microsoft_addresses() {
        for a in [
            "a@outlook.com",
            "a@Hotmail.co.uk",
            "a@live.be",
            "a@msn.com",
            "a@outlook.be",
        ] {
            assert!(is_personal_address(a), "{a}");
        }
        for a in [
            "a@contoso.com",
            "a@outlook.example.org.uk",
            "nope",
            "a@contoso.onmicrosoft.com",
        ] {
            assert!(!is_personal_address(a), "{a}");
        }
    }
}
