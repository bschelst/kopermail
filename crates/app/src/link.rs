// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The sessions of the app for the terminal version (kopermail-tui), so both can run
//! at the same time: the tui borrows the session of a account in stead of starting a
//! second browser or a second gateway connection for it. See `mail::link`.

use std::collections::HashMap;

use mail::link::Linked;
use outlook_core::SessionState;
use session::SessionHandle;

use crate::state::Shell;

fn state_text(s: &SessionState) -> String {
    match s {
        SessionState::Idle => "not started".into(),
        SessionState::Starting => "starting".into(),
        SessionState::OpeningSignIn => "opens the sign-in window".into(),
        SessionState::NeedsSignIn => "needs a sign-in in the app".into(),
        SessionState::Ready { .. } => "signed in".into(),
        SessionState::Failed(e) => format!("failed: {e}"),
    }
}

impl Shell {
    /// The sessions as they are now, for the link. After every session event and every
    /// change of accounts.
    pub(crate) fn publish_link(&self) {
        let mut map = HashMap::new();
        let mut put = |id: &str, handle: Option<SessionHandle>, s: &SessionState| {
            if let Some(handle) = handle {
                let linked = Linked {
                    handle,
                    ready: matches!(s, SessionState::Ready { .. }),
                    state: state_text(s),
                };
                map.insert(id.to_owned(), linked);
            }
        };
        put(&self.active_id, self.handle.clone(), &self.session);
        for o in &self.others {
            put(&o.id, o.handle.clone(), &o.session);
        }
        *self.link.write().unwrap_or_else(|e| e.into_inner()) = map;
    }

    /// The socket the tui asks on. Runs as long as the app.
    pub(crate) fn start_link(&self) {
        self.publish_link();
        let registry = self.link.clone();
        self.rt.spawn(async move {
            if let Err(e) = mail::link::serve(registry).await {
                tracing::warn!("link for the terminal version not started: {e:#}");
            }
        });
    }
}
