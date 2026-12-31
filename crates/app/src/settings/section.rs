// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The sections of the settings window, with their icon, name and search words.

use lang::tk;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Section {
    General,
    Notifications,
    Appearance,
    Addons,
    Mail,
    Compose,
    Sync,
    Translate,
    Signatures,
    AutoReplies,
    Rules,
    ColourRules,
    Privacy,
    Encryption,
    Storage,
    MailboxStorage,
    StorageOffline,
    StorageCleanup,
    Regional,
    Calendar,
    Lock,
    Shortcuts,
    Todo,
    Agents,
    Mcp,
    Account,
    DavAccounts,
    Gateway,
    Developer,
    Help,
    About,
}

impl Section {
    /// The icon in front of it in the settings menu.
    pub fn icon(self) -> gpui_kit::assets::IconName {
        use gpui_kit::assets::IconName as I;
        match self {
            Self::General => I::Settings,
            Self::Notifications => I::Bell,
            Self::Appearance => I::Paintbrush,
            Self::Addons => I::Palette,
            Self::Mail => I::Mail,
            Self::Compose => I::SquarePen,
            Self::Sync => I::RefreshCw,
            Self::Translate => I::Languages,
            Self::Signatures => I::FileText,
            Self::AutoReplies => I::Reply,
            Self::Rules => I::List,
            Self::ColourRules => I::Paintbrush,
            Self::Privacy => I::ShieldBan,
            Self::Encryption => I::ShieldCheck,
            Self::Storage => I::Archive,
            Self::MailboxStorage => I::Server,
            Self::StorageOffline => I::CloudDownload,
            Self::StorageCleanup => I::Eraser,
            Self::Regional => I::Clock,
            Self::Todo => I::SquareCheck,
            Self::Calendar => I::Calendar,
            Self::Lock => I::ShieldAlert,
            Self::Shortcuts => I::Keyboard,
            Self::Agents => I::Sparkles,
            Self::Mcp => I::Network,
            Self::Account => I::User,
            Self::DavAccounts => I::BookUser,
            Self::Gateway => I::Network,
            Self::Developer => I::SquareTerminal,
            Self::Help => I::CircleQuestionMark,
            Self::About => I::Info,
        }
    }

    /// Words a search in the settings finds this page by, besides its name. Behind the | is
    /// what counts, a translator can put the words of the own language there.
    fn keywords(self) -> &'static str {
        match self {
            Self::General => tk!("search words|browser hidden start tray close holidays statistics stats presence teams status online dot photo photos picture avatar clear login sign in autostart startup boot proxy socks socks5 network settings file reset"),
            Self::Notifications => tk!("search words|sound bell popup desktop preview quiet mute"),
            Self::Appearance => tk!("search words|theme dark light mails colour color scheme font size zoom compact ribbon picture header name title"),
            Self::Mail => tk!("search words|reading pane layout conversation focused other preview mark read fold quotes drawing engine attachments download folder save"),
            Self::Compose => tk!("search words|compose write reply html plain text receipt undo send spelling spell dictionary languages emoji emoticons dictate dictation speech voice microphone"),
            Self::Sync => tk!("search words|sync minutes push idle imap download ahead fetch"),
            Self::Translate => tk!("search words|translate translation deepl libretranslate language key server"),
            Self::Addons => tk!("search words|addons add-ons add on themes theme gallery github colours colors pictures background extension"),
            Self::Signatures => tk!("search words|signature template snippet quotes cookie"),
            Self::AutoReplies => tk!("search words|out of office away vacation holiday automatic reply"),
            Self::Rules => tk!("search words|rule filter move inbox"),
            Self::ColourRules => tk!("search words|colour color rules conditional formatting highlight message list sender subject"),
            Self::Privacy => tk!("search words|privacy security tracker trackers tracking pixel spy links utm clean block phishing look-alike lookalike external sender warning pictures images remote internet trusted senders read receipts"),
            Self::Encryption => tk!("search words|encrypt encryption sign key gpg openpgp pgp certificate smime s/mime p12 pfx x509"),
            Self::Storage => tk!("search words|storage disk usage space size cache location account local file backup export restore"),
            Self::MailboxStorage => tk!("search words|storage mailbox server quota full space size folder empty deleted items"),
            Self::StorageOffline => tk!("search words|storage offline available folders accounts attachments files full texts opened mails kept cache"),
            Self::StorageCleanup => tk!("search words|storage clean cleanup compact clear cache keep period days sync delete free space"),
            Self::Regional => tk!("search words|language translation taal sprache langue idioma time zone format 24 hour week start date month names numbers"),
            Self::Calendar => tk!("search words|calendar working hours work days work week all accounts combined teams meetings join rusty teams browser"),
            Self::Todo => tk!("search words|to do tasks delete confirm starred important planned smart lists"),
            Self::Shortcuts => tk!("search words|keyboard shortcuts keys hotkeys keymap bindings"),
            Self::Lock => tk!("search words|lock pin code screen auto lock minutes security privacy"),
            Self::Agents => tk!("search words|ai assistant prompt instructions summarize translate"),
            Self::Mcp => tk!("search words|token port agents server folders"),
            Self::Account => tk!("search words|account sign in sign out add remove imap pop outlook.com gmail google client id colour hide hidden folders cc bcc copies combined inbox browser profile groups"),
            Self::DavAccounts => tk!("search words|caldav carddav dav calendar contacts address books groups distribution list on this computer local nextcloud radicale baikal sogo icloud fastmail"),
            Self::Gateway => tk!("search words|gateway gateways vm windows remote browser edge chrome other machine"),
            Self::Developer => tk!("search words|log debug endpoints settings file json reload"),
            Self::Help => tk!("search words|help faq problems"),
            Self::About => tk!("search words|version licence license update updates"),
        }
    }

    /// Product names, those are the same in every language. Cut in two, the words stay searchable.
    fn products(self) -> &'static str {
        if self == Self::Agents { concat!("cl", "aude co", "dex") } else { "" }
    }

    /// Does a search text find this page (its name or one of its words)?
    pub fn matches(self, q: &str) -> bool {
        let q = q.trim().to_lowercase();
        // the english name and words always count too, a manual or a colleague can use those
        // without the "search words|" in front, that is only for the translators
        let english = self.keywords().split_once('|').map_or("", |(_, w)| w);
        let words = format!("{} {} {english} {} {}", self.label(), self.name(), lang::text_in(self.keywords()), self.products()).to_lowercase();
        // every word must be there, "teams meetings" found nothing before
        q.is_empty() || words.contains(&q) || q.split_whitespace().all(|word| words.contains(word))
    }

    /// The name on the screen.
    pub fn label(self) -> &'static str {
        lang::text(self.name())
    }

    fn name(self) -> &'static str {
        match self {
            Self::General => tk!("General"),
            Self::Notifications => tk!("Notifications"),
            Self::Appearance => tk!("Appearance"),
            Self::Addons => tk!("Add-ons"),
            Self::Mail => tk!("Reading & layout"),
            Self::Compose => tk!("Compose & reply"),
            Self::Sync => tk!("Sync"),
            Self::Translate => tk!("Translate"),
            Self::Signatures => tk!("Signatures & templates"),
            Self::AutoReplies => tk!("Automatic replies"),
            Self::Rules => tk!("Rules"),
            Self::ColourRules => tk!("Colour rules"),
            Self::Privacy => tk!("Privacy & security"),
            Self::Encryption => tk!("Encryption"),
            Self::Storage => tk!("Disk usage"),
            Self::MailboxStorage => tk!("Mailbox on the server"),
            Self::StorageOffline => tk!("Kept offline"),
            Self::StorageCleanup => tk!("Clean up"),
            Self::Regional => tk!("Regional"),
            Self::Todo => tk!("To Do"),
            Self::Calendar => tk!("Calendar"),
            Self::Lock => tk!("Lock"),
            Self::Shortcuts => tk!("Keyboard shortcuts"),
            Self::Agents => tk!("AI assistants"),
            Self::Mcp => tk!("Local server (MCP)"),
            Self::Account => tk!("Accounts"),
            Self::DavAccounts => tk!("Calendar & contact accounts"),
            Self::Gateway => tk!("Gateways"),
            Self::Developer => tk!("Developer"),
            Self::Help => tk!("Help"),
            Self::About => tk!("About"),
        }
    }
}
