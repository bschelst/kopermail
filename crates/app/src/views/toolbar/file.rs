// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The File menu.

use lang::tr;
use super::*;

impl Shell {
    /// File, like outlook: account info, download, print, settings. The other pages
    /// (`mail` false) get only the parts that are not about a mail.
    pub(in crate::views) fn file_menu(&self, mail: bool, cx: &mut Context<Self>) -> impl IntoElement {
        let this = cx.entity().downgrade();
        let has = self.selected().is_some();
        // only with a microsoft 365 account: imap and outlook.com have no shared ones
        let can_share = mail && self.shared_owner().is_some();
        let has_pin = self.has_pin();
        // imported mail goes in imap folders, the menu has no tooltips so the label says it
        let can_import = matches!(
            self.kind_of(&self.active_id),
            settings::AccountKind::Imap { .. }
        );
        Button::new("tb-file")
            .label(tr!("File"))
            .small()
            .ghost()
            .dropdown_menu(move |menu, _, _| {
                let t = this.clone();
                let section = move |s: crate::settings::Section| {
                    let t = t.clone();
                    move |_: &gpui::ClickEvent, window: &mut gpui::Window, cx: &mut gpui::App| {
                        let _ = t.update(cx, |sh, cx| {
                            sh.open_section(s, window, cx);
                            cx.notify();
                        });
                    }
                };
                let act = |f: fn(&mut Shell, &mut Context<Shell>)| {
                    let t = this.clone();
                    move |_: &gpui::ClickEvent, _: &mut gpui::Window, cx: &mut gpui::App| {
                        let _ = t.update(cx, |sh, cx| {
                            f(sh, cx);
                            cx.notify();
                        });
                    }
                };
                let shared = {
                    let t = this.clone();
                    move |_: &gpui::ClickEvent, window: &mut gpui::Window, cx: &mut gpui::App| {
                        let _ = t.update(cx, |sh, cx| {
                            // more microsoft 365 accounts: the choice through which one is
                            // made in Settings > Account
                            if sh.m365_accounts().len() > 1 {
                                sh.open_section(crate::settings::Section::Account, window, cx);
                            } else {
                                sh.ask_shared_mailbox(None, window, cx);
                            }
                        });
                    }
                };
                menu.item(
                    PopupMenuItem::new(tr!("Account info"))
                        .icon(IconName::User)
                        .on_click(section(crate::settings::Section::Account)),
                )
                .when(has_pin, |m| {
                    m.item(
                        PopupMenuItem::new(tr!("Lock now"))
                            .icon(IconName::ShieldAlert)
                            .on_click(act(|s, cx| s.lock_now(cx))),
                    )
                })
                .when(can_share, |m| {
                    m.item(
                        PopupMenuItem::new(tr!("Open shared mailbox..."))
                            .icon(IconName::Users)
                            .on_click(shared),
                    )
                })
                .when(mail, |m| {
                    m.separator()
                        .item(
                            PopupMenuItem::new(tr!("Download this mail (.eml)"))
                                .icon(IconName::Download)
                                .disabled(!has)
                                .on_click(act(|s, cx| s.save_as_eml(cx))),
                        )
                        .item(
                            PopupMenuItem::new(tr!("Print"))
                                .icon(IconName::Printer)
                                .disabled(!has)
                                .on_click(act(|s, cx| s.print_mail(cx))),
                        )
                        .item(
                            PopupMenuItem::new(tr!("Save as PDF..."))
                                .icon(IconName::Download)
                                .disabled(!has)
                                .on_click(act(|s, cx| s.save_mail_pdf(cx))),
                        )
                })
                .separator()
                .item(
                    PopupMenuItem::new(tr!("Open saved mail (.eml)..."))
                        .icon(IconName::Mail)
                        .on_click(act(|s, cx| s.pick_eml(cx))),
                )
                .item(
                    PopupMenuItem::new(tr!("Open Outlook data file (.pst)..."))
                        .icon(IconName::FolderOpen)
                        .on_click(act(|s, cx| s.open_pst_dialog(cx))),
                )
                .item(
                    PopupMenuItem::new(if can_import {
                        tr!("Import mail (mbox, Maildir, .eml, Thunderbird)...")
                    } else {
                        tr!("Import mail (needs an IMAP account)")
                    })
                    .icon(IconName::FolderInput)
                    .disabled(!can_import)
                    .on_click(act(|s, cx| s.open_mail_import(cx))),
                )
                .when(mail, |m| {
                    m.item(
                        PopupMenuItem::new(tr!("Export to Outlook data file (.pst)..."))
                            .icon(IconName::Download)
                            .on_click(act(|s, cx| s.open_pst_export(cx))),
                    )
                })
                .separator()
                .item(
                    PopupMenuItem::new(tr!("Settings"))
                        .icon(IconName::Settings)
                        .on_click(section(crate::settings::Section::General)),
                )
                // the whole app, also when it closes to the tray. The cleanup is in
                // on_app_quit, same as Quit of the tray
                .separator()
                .item(
                    PopupMenuItem::new(tr!("Exit"))
                        .icon(IconName::Close)
                        .on_click(|_, _, cx| cx.quit()),
                )
            })
    }
}
