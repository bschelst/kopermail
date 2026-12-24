// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Settings > Privacy & security: tracker protection (off until the user turns it on)
//! and the phishing warnings.

use gpui::{
    Context, Div, ParentElement as _, StatefulInteractiveElement as _, Styled as _,
    prelude::FluentBuilder as _,
};
use gpui_kit::component::v_flex;

use crate::state::Shell;
use crate::theme::Palette;
use crate::ui;

impl Shell {
    pub(super) fn page_privacy(&self, p: &Palette, cx: &mut Context<Self>) -> Div {
        let v = self.settings.privacy;
        v_flex()
            .child(ui::heading("Privacy & security", p))
            .child(ui::section_title("Trackers", p).pt_2())
            .child(ui::caption(
                "Mailing tools hide a tiny picture in a mail to see when and where you open it, \
                 and put codes in links to see who clicked. This is all done in Kopermail, \
                 nothing goes to a server.",
                p,
            ))
            .child(
                ui::toggle_row(
                    "privacy-trackers",
                    "Block trackers",
                    Some(
                        "Spy pictures are taken out of a mail before it is shown, also when you \
                         click Show pictures. Above the mail you see how many were blocked.",
                    ),
                    v.block_trackers,
                    p,
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    this.update_settings(
                        |s| s.privacy.block_trackers = !s.privacy.block_trackers,
                        cx,
                    );
                    // the drawn mails had the old rule, the open one is drawn again
                    // a Show pictures click stays
                    let shown = this.mail_view.key.as_ref().is_some_and(|k| k.1);
                    this.forget_drawn();
                    this.render_mail(shown, cx);
                    cx.notify();
                })),
            )
            .child(self.toggle(
                "privacy-links",
                "Clean links",
                Some(
                    "When you open a link, tracking codes like utm_source, fbclid and gclid are \
                     taken out first. The page itself stays the same.",
                ),
                v.clean_links,
                |s| s.privacy.clean_links = !s.privacy.clean_links,
                p,
                cx,
            ))
            .when(v.block_trackers || v.clean_links, |d| {
                d.child(ui::caption(
                    "This finds the usual trackers, not every one: tiny or hidden pictures \
                     and known tracking services. A tracker in a background or a style of \
                     the mail still loads when you show the pictures. Links that go over a \
                     tracking server first can not be cleaned without opening them.",
                    p,
                ))
            })
            .child(ui::section_title("Phishing warnings", p))
            .child(self.toggle(
                "privacy-warn-links",
                "Warn about misleading links",
                Some(
                    "When the text of a link shows one website but the link goes to an other \
                     one, you are asked first before it opens.",
                ),
                v.warn_links,
                |s| s.privacy.warn_links = !s.privacy.warn_links,
                p,
                cx,
            ))
            .child(self.toggle(
                "privacy-warn-lookalike",
                "Warn about look-alike senders",
                Some(
                    "A warning above mail from a domain that only looks like yours or like a \
                     known one, like rnicrosoft.com or paypa1.com.",
                ),
                v.warn_lookalike,
                |s| s.privacy.warn_lookalike = !s.privacy.warn_lookalike,
                p,
                cx,
            ))
            .child(self.toggle(
                "privacy-external",
                "Mark external senders",
                Some(
                    "A small bar above mail from outside your organisation. Only for work \
                     accounts with their own domain, not for gmail.com or outlook.com.",
                ),
                v.external_banner,
                |s| s.privacy.external_banner = !s.privacy.external_banner,
                p,
                cx,
            ))
    }
}
