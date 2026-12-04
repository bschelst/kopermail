// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The Statistics window of a folder or an account: a header with icon, name and
//! address, then "On the server" and "On this computer" apart, so "Unread 1731" next
//! to "Unread in the cache 63" no longer reads like a contradiction. A bar shows how
//! much of it is on this computer.

use gpui::{Div, FontWeight, ParentElement as _, SharedString, Styled as _, div, px, relative};
use gpui_kit::assets::IconName;
use gpui_kit::component::{h_flex, v_flex};
use outlook_core::Folder;
use store::FolderStats;

use crate::settings::human_size;
use crate::state::Shell;
use crate::theme::Palette;

/// What the window shows.
#[derive(Clone, Debug)]
pub(crate) struct StatsCard {
    pub icon: IconName,
    pub name: String,
    pub subtitle: String,
    pub server: Vec<(&'static str, String)>,
    pub local: Vec<(&'static str, String)>,
    /// mails on this computer of all there are, when both are known
    pub share: Option<(u64, u64)>,
}

/// The part of the bar that is filled, 0 to 1.
pub(crate) fn share_part(cached: u64, total: u64) -> f32 {
    if total == 0 {
        return 0.;
    }
    (cached as f64 / total as f64).clamp(0., 1.) as f32
}

/// "63 of 1,731 mails are on this computer"
pub(crate) fn share_line(cached: u64, total: u64) -> String {
    if cached >= total {
        return format!("All {} mails are on this computer", group(total));
    }
    format!("{} of {} mails are on this computer", group(cached), group(total))
}

/// 1731 as "1,731": long numbers are easier to read
pub(crate) fn group(n: u64) -> String {
    let s = n.to_string();
    let mut out = String::with_capacity(s.len() + s.len() / 3);
    for (i, ch) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(ch);
    }
    out
}

fn day(t: i64) -> String {
    chrono::DateTime::from_timestamp(t, 0)
        .filter(|_| t > 0)
        .map(|d| d.with_timezone(&chrono::Local).format("%-d %b %Y").to_string())
        .unwrap_or_else(|| "-".into())
}

/// The window for one folder.
pub(crate) fn folder_card(
    f: &Folder,
    subfolders: usize,
    st: &FolderStats,
    local: Option<u64>,
    icon: IconName,
    address: String,
) -> StatsCard {
    let mut server = vec![("Unread", group(u64::from(f.unread)))];
    if f.total > 0 {
        server.push(("Total mails", group(u64::from(f.total))));
    }
    server.push(("Subfolders", subfolders.to_string()));
    let range = if st.messages == 0 {
        "-".to_owned()
    } else {
        format!("{} to {}", day(st.oldest), day(st.newest))
    };
    StatsCard {
        icon,
        name: f.name.clone(),
        subtitle: address,
        server,
        local: vec![
            ("Cached mails", group(st.messages)),
            ("Unread in the cache", group(st.unread)),
            ("Full texts", group(st.bodies)),
            ("Local storage used", local.map_or_else(|| "-".into(), human_size)),
            ("Cached from", range),
        ],
        share: (f.total > 0).then(|| (st.messages, u64::from(f.total))),
    }
}

fn rows(title: &'static str, list: &[(&'static str, String)], p: &Palette) -> Div {
    let mut col = v_flex().gap_1().child(
        div()
            .pb_1()
            .mb_1()
            .border_b_1()
            .border_color(p.border)
            .text_sm()
            .font_weight(FontWeight::SEMIBOLD)
            .child(title),
    );
    for (k, v) in list {
        col = col.child(
            h_flex()
                .justify_between()
                .gap_4()
                .text_sm()
                .child(div().text_color(p.muted).child(*k))
                // right aligned, the digits under each other
                .child(div().flex_none().text_color(p.text).child(SharedString::from(v.clone()))),
        );
    }
    col
}

/// The inside of the window, under the title of the dialog.
pub(crate) fn body(c: &StatsCard, p: &Palette) -> Div {
    let head = h_flex()
        .gap_3()
        .items_center()
        .child(
            div()
                .flex_none()
                .size(px(40.))
                .rounded_full()
                .flex()
                .items_center()
                .justify_center()
                .bg(p.accent.opacity(0.12))
                .text_color(p.accent)
                .child(gpui_kit::component::Icon::new(c.icon).size(px(20.))),
        )
        .child(
            v_flex()
                .min_w_0()
                .child(
                    div()
                        .text_lg()
                        .font_weight(FontWeight::SEMIBOLD)
                        .truncate()
                        .child(SharedString::from(c.name.clone())),
                )
                .when_text(&c.subtitle, p),
        );
    let mut out = v_flex().gap_5().p_6().child(head);
    if !c.server.is_empty() {
        out = out.child(rows("On the server", &c.server, p));
    }
    let mut local = rows("On this computer", &c.local, p);
    if let Some((cached, total)) = c.share {
        local = local.child(
            v_flex()
                .pt_2()
                .gap_1()
                .child(
                    div()
                        .h(px(6.))
                        .w_full()
                        .rounded_full()
                        .bg(p.border)
                        .child(
                            div()
                                .h_full()
                                .rounded_full()
                                .bg(p.accent)
                                .w(relative(share_part(cached, total))),
                        ),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(p.muted)
                        .child(share_line(cached, total)),
                ),
        );
    }
    out.child(local)
}

/// a muted subtitle line, only when there is text
trait WhenText {
    fn when_text(self, t: &str, p: &Palette) -> Self;
}

impl WhenText for Div {
    fn when_text(self, t: &str, p: &Palette) -> Self {
        if t.trim().is_empty() {
            return self;
        }
        self.child(
            div()
                .text_sm()
                .text_color(p.muted)
                .truncate()
                .child(SharedString::from(t.to_owned())),
        )
    }
}

impl Shell {
    /// The window for a folder of any account, from its cache.
    pub(crate) fn folder_card_of(
        &self,
        store: &std::sync::Arc<std::sync::Mutex<store::Store>>,
        folders: &[Folder],
        f: &Folder,
    ) -> StatsCard {
        let subfolders = folders.iter().filter(|c| c.parent_id.as_deref() == Some(f.id.as_str())).count();
        let (st, local) = store
            .lock()
            .ok()
            .map(|s| {
                (
                    s.folder_stats(&f.id).ok().unwrap_or_default(),
                    s.offline_count(&f.id).ok().map(|o| o.bytes),
                )
            })
            .unwrap_or_default();
        let owner = self
            .others
            .iter()
            .find(|o| o.folders.iter().any(|x| x.id == f.id))
            .map(|o| o.address.clone())
            .unwrap_or_else(|| self.active_address());
        folder_card(f, subfolders, &st, local, self.folder_icon(&f.id, &f.name), owner)
    }

    /// The window for the open account: its folders added up.
    pub(crate) fn account_card(&self) -> StatsCard {
        let unread: u64 = self.folders.iter().map(|f| u64::from(f.unread)).sum();
        let total: u64 = self.folders.iter().map(|f| u64::from(f.total)).sum();
        let stats = self
            .storage_stats
            .or_else(|| self.store.try_lock().ok().and_then(|s| s.stats().ok()));
        let sync = match &self.sync {
            crate::sync::SyncStatus::Idle => "not yet",
            crate::sync::SyncStatus::Running => "running",
            crate::sync::SyncStatus::Done(_) => "done",
            crate::sync::SyncStatus::Failed(_) => "failed",
        };
        let mut server = vec![("Unread", group(unread))];
        if total > 0 {
            server.push(("Total mails", group(total)));
        }
        server.push(("Folders", self.folders.len().to_string()));
        let mut local = Vec::new();
        if let Some(s) = stats {
            local.push(("Cached mails", group(s.messages)));
            local.push(("Full texts", group(s.bodies)));
            local.push(("Local storage used", human_size(s.bytes)));
        }
        local.push(("Last sync", sync.to_owned()));
        let (name, address) = match &self.account {
            Some((n, a)) if !n.is_empty() => (n.clone(), a.clone()),
            Some((_, a)) => (a.clone(), String::new()),
            None => (self.account_name(&self.active_id), self.active_address()),
        };
        // no second line with the same text
        let address = if address.eq_ignore_ascii_case(&name) { String::new() } else { address };
        StatsCard {
            icon: IconName::User,
            name,
            subtitle: address,
            server,
            local,
            share: stats.filter(|_| total > 0).map(|s| (s.messages, total)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_get_thousands_marks() {
        assert_eq!(group(0), "0");
        assert_eq!(group(999), "999");
        assert_eq!(group(1731), "1,731");
        assert_eq!(group(1_234_567), "1,234,567");
    }

    #[test]
    fn the_share_line_and_bar() {
        assert_eq!(share_line(63, 1731), "63 of 1,731 mails are on this computer");
        assert_eq!(share_line(10, 10), "All 10 mails are on this computer");
        assert_eq!(share_part(0, 0), 0.);
        assert!((share_part(1, 4) - 0.25).abs() < 1e-6);
        assert_eq!(share_part(9, 4), 1.);
    }

    #[test]
    fn a_folder_keeps_server_and_cache_apart() {
        let f = Folder {
            id: "i".into(),
            name: "Inbox".into(),
            unread: 1731,
            parent_id: None,
            total: 4000,
        };
        let st = FolderStats { messages: 63, unread: 12, bodies: 5, oldest: 0, newest: 0 };
        let c = folder_card(&f, 2, &st, None, IconName::Inbox, "a@example.com".into());
        assert_eq!(c.server[0], ("Unread", "1,731".to_owned()));
        assert!(c.local.iter().any(|(k, v)| *k == "Unread in the cache" && v == "12"));
        assert_eq!(c.share, Some((63, 4000)));
    }
}
