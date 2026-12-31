// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The sections of the settings window, with their icon, name and search words.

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

    /// Words a search in the settings finds this page by, besides its name.
    fn keywords(self) -> &'static str {
        match self {
            Self::General => {
                "browser hidden start tray close holidays statistics stats presence teams status online dot photo photos picture avatar clear login sign in autostart startup boot proxy socks socks5 network settings file reset"
            }
            Self::Notifications => "sound bell popup desktop preview quiet mute",
            Self::Appearance => {
                "theme dark light mails colour color scheme font size zoom compact ribbon picture header name title"
            }
            Self::Mail => {
                "reading pane layout conversation focused other preview mark read fold quotes drawing engine attachments download folder save"
            }
            Self::Compose => {
                "compose write reply html plain text receipt undo send spelling spell dictionary languages emoji emoticons dictate dictation speech voice microphone"
            }
            Self::Sync => "sync minutes push idle imap download ahead fetch",
            Self::Translate => "translate translation deepl libretranslate language key server",
            Self::Addons => "addons add-ons add on themes theme gallery github colours colors pictures background extension",
            Self::Signatures => "signature template snippet quotes cookie",
            Self::AutoReplies => "out of office away vacation holiday automatic reply",
            Self::Rules => "rule filter move inbox",
            Self::ColourRules => {
                "colour color rules conditional formatting highlight message list sender subject"
            }
            Self::Privacy => {
                "privacy security tracker trackers tracking pixel spy links utm clean block phishing look-alike lookalike external sender warning pictures images remote internet trusted senders read receipts"
            }
            Self::Encryption => {
                "encrypt encryption sign key gpg openpgp pgp certificate smime s/mime p12 pfx x509"
            }
            Self::Storage => "storage disk usage space size cache location account local file backup export restore",
            Self::MailboxStorage => {
                "storage mailbox server quota full space size folder empty deleted items"
            }
            Self::StorageOffline => {
                "storage offline available folders accounts attachments files full texts opened mails kept cache"
            }
            Self::StorageCleanup => {
                "storage clean cleanup compact clear cache keep period days sync delete free space"
            }
            Self::Regional => "language translation taal sprache langue idioma time zone format 24 hour week start date month names numbers",
            Self::Calendar => {
                "calendar working hours work days work week all accounts combined teams meetings join rusty teams browser"
            }
            Self::Todo => "to do tasks delete confirm starred important planned smart lists",
            Self::Shortcuts => "keyboard shortcuts keys hotkeys keymap bindings",
            Self::Lock => "lock pin code screen auto lock minutes security privacy",
            // product names cut in two, the words stay searchable
            Self::Agents => concat!("ai assistant cl", "aude co", "dex prompt instructions summarize translate"),
            Self::Mcp => "token port agents server folders",
            Self::Account => {
                "account sign in sign out add remove imap pop outlook.com gmail google client id colour hide hidden folders cc bcc copies combined inbox browser profile groups"
            }
            Self::DavAccounts => {
                "caldav carddav dav calendar contacts address books groups distribution list on this computer local nextcloud radicale baikal sogo icloud fastmail"
            }
            Self::Gateway => "gateway gateways vm windows remote browser edge chrome other machine",
            Self::Developer => "log debug endpoints settings file json reload",
            Self::Help => "help faq problems",
            Self::About => "version licence license update updates",
        }
    }

    /// Does a search text find this page (its name or one of its words)?
    pub fn matches(self, q: &str) -> bool {
        let q = q.trim().to_lowercase();
        let label = self.label().to_lowercase();
        // every word must be there, "teams meetings" found nothing before
        q.is_empty()
            || label.contains(&q)
            || q.split_whitespace().all(|word| {
                label.contains(word) || self.keywords().split(' ').any(|k| k.contains(word))
            })
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::General => "General",
            Self::Notifications => "Notifications",
            Self::Appearance => "Appearance",
            Self::Addons => "Add-ons",
            Self::Mail => "Reading & layout",
            Self::Compose => "Compose & reply",
            Self::Sync => "Sync",
            Self::Translate => "Translate",
            Self::Signatures => "Signatures & templates",
            Self::AutoReplies => "Automatic replies",
            Self::Rules => "Rules",
            Self::ColourRules => "Colour rules",
            Self::Privacy => "Privacy & security",
            Self::Encryption => "Encryption",
            Self::Storage => "Disk usage",
            Self::MailboxStorage => "Mailbox on the server",
            Self::StorageOffline => "Kept offline",
            Self::StorageCleanup => "Clean up",
            Self::Regional => "Regional",
            Self::Todo => "To Do",
            Self::Calendar => "Calendar",
            Self::Lock => "Lock",
            Self::Shortcuts => "Keyboard shortcuts",
            Self::Agents => "AI assistants",
            Self::Mcp => "Local server (MCP)",
            Self::Account => "Accounts",
            Self::DavAccounts => "Calendar & contact accounts",
            Self::Gateway => "Gateways",
            Self::Developer => "Developer",
            Self::Help => "Help",
            Self::About => "About",
        }
    }
}
