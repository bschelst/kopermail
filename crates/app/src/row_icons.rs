// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The icon in front of a settings row, by the name of the row. All pages draw their
//! rows with `ui::row`, so one list gives every page its icons. A test reads the pages:
//! a new row without a icon does not pass it.

use gpui_kit::assets::IconName as I;

/// None for a row that is not in the list, like the name of a folder or an account.
pub(crate) fn icon_of(label: &str) -> Option<I> {
    let icon = match label {
        // general
        "Session browser" => I::Globe,
        "Hidden browser" => I::EyeOff,
        "Start Kopermail when you sign in" => I::Zap,
        "Start minimized" => I::WindowMinimize,
        "Close to tray" => I::WindowClose,
        "Statistics page" => I::ChartColumn,
        "Teams presence" => I::CircleCheck,
        "Photos of people" => I::Users,
        "Saved photos" => I::Image,
        "Proxy" | "Proxy address" => I::Network,
        "Name of this computer" => I::Monitor,
        "Reset all settings" => I::RotateCcw,
        "Backup of settings and accounts" => I::Save,
        "Translate mails with" | "Translate into" => I::Languages,
        "LibreTranslate server" => I::Server,
        // notifications
        "Desktop notifications" => I::Bell,
        "Show in the app" => I::BellRing,
        "Play a sound" | "Sound" => I::FileMusic,
        "Show sender and subject" => I::Eye,
        "Unread count on the app icon" => I::MailBadge,
        "Pop up new meeting invites" => I::CalendarPlus,
        "Meeting reminders" => I::AlarmClock,
        "Popups go away after" | "Time between reminders" => I::Clock,
        "Remind me before a meeting" => I::CalendarClock,
        "Remind again if not answered" => I::RefreshCw,
        // appearance
        "Name at the top" => I::Tag,
        "Theme" => I::Paintbrush,
        "Color scheme" => I::Palette,
        "Background picture" => I::Image,
        "Font size" => I::Baseline,
        "Compact list" => I::Rows3,
        "Big ribbon" => I::PanelTop,
        "Use the system title bar" => I::WindowMaximize,
        "Emoji" => I::FaceSlightlySmiling,
        "Skin tone" => I::User,
        "Reading pane" => I::PanelRight,
        // mail
        "Mark as read" => I::MailOpen,
        "Group by conversation" => I::MessagesSquare,
        "Focused Inbox" => I::Inbox,
        "Write new mail as HTML" => I::SquarePen,
        "Ask a read receipt on every mail" => I::CheckCheck,
        "Read receipts asked by others" => I::BadgeCheck,
        "Undo send" => I::Undo2,
        "Sync by itself" => I::RefreshCw,
        "Push new mail (IMAP IDLE)" => I::Zap,
        "Check the inbox every" => I::Clock,
        "Save attachments in" => I::FolderDown,
        "Check spelling" => I::Languages,
        "Turn :) and friends into emoji" => I::FaceSlightlySmiling,
        "Always load pictures from the internet" => I::Image,
        "Pictures always load from" => I::UserPlus,
        "Fold the old mail under a reply" => I::Quote,
        "New drawing engine (experimental)" => I::Paintbrush,
        // automatic replies and rules
        "Status" => I::CircleCheck,
        "From / until" => I::CalendarDays,
        "Inside your organization" => I::Building2,
        "Outside your organization" => I::Globe,
        "Enabled" => I::Check,
        // privacy
        "Block trackers" => I::ShieldBan,
        "Clean links" => I::Link,
        "Warn about misleading links" => I::TriangleAlert,
        "Warn about look-alike senders" => I::ShieldAlert,
        "Mark external senders" => I::ExternalLink,
        // pgp and s/mime
        "Sign new mail" => I::BadgeCheck,
        "Encrypt new mail" => I::Lock,
        // lock
        "PIN" => I::Hash,
        "Pattern" => I::Grid3x3,
        "Lock after" => I::Clock,
        "Lock at start" | "Lock now" => I::Lock,
        // calendar, regional and to do
        "All accounts in one calendar" | "Combined calendar" => I::CalendarDays,
        "Calendars & contacts (CalDAV / CardDAV)" => I::CalendarSync,
        "Working hours" => I::Briefcase,
        "Join Teams meetings in" => I::Video,
        "Work days" | "Week starts on" | "Date format" => I::CalendarDays,
        "Time format" => I::Clock,
        "Confirm before deleting" => I::Trash,
        "Add new tasks on top" => I::ListIndentIncrease,
        "Move starred tasks to the top" | "Important" => I::Star,
        "Planned" => I::CalendarClock,
        // accounts and gateway
        "Combined inbox" => I::Inbox,
        "Email address" => I::AtSign,
        "Browser profile" => I::User,
        "Sign out" => I::LogOut,
        "Google sign-in (Gmail)" => I::Mail,
        "Run new Microsoft accounts through the default gateway" => I::Network,
        // ai and mcp
        "AI features" => I::Sparkles,
        "Enable MCP server" => I::Server,
        "Allow reply proposals" => I::Reply,
        "Server address" => I::Link,
        "Port" => I::Network,
        // storage
        "Mail cache" => I::Archive,
        "In use" => I::ChartPie,
        "Location" => I::FolderOpen,
        "Full texts kept" => I::FileText,
        "Attachments up to" => I::Paperclip,
        "Keep mail for" => I::CalendarClock,
        "Clean up after every sync" | "Maintenance" => I::BrushCleaning,
        "Compact after cleanup" => I::FileArchive,
        "Clear cache" => I::Eraser,
        // help, about and developer
        "Sign-in does not start" => I::CircleQuestionMark,
        "Company blocks the session" => I::Ban,
        "Settings file" => I::Braces,
        "License" => I::BookOpen,
        "Source code" => I::ExternalLink,
        "Check for updates automatically" => I::RefreshCw,
        "Updates" => I::Download,
        "Log level" => I::ListFilter,
        "Write the log to a file" => I::FileText,
        "Keep a log of sent mail" => I::Send,
        "Put the subject in the sent log too" => I::Mail,
        "Log folder" => I::FolderOpen,
        l if l == ::settings::DISPLAY_NAME => I::Mail,
        l if l.starts_with("Sync ") => I::RefreshCw,
        _ => return None,
    };
    Some(icon)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The first text in quotes at the start of `s`, and the rest after it.
    fn quoted(s: &str) -> Option<(&str, &str)> {
        s.trim_start().strip_prefix('"')?.split_once('"')
    }

    /// The names of the rows written out in a source file.
    fn rows_in(source: &str) -> Vec<String> {
        let mut out = Vec::new();
        for (i, _) in source.match_indices("ui::row(") {
            out.extend(quoted(&source[i + 8..]).map(|(l, _)| l.to_owned()));
        }
        for start in ["ui::toggle_row(", "self.toggle("] {
            for (i, _) in source.match_indices(start) {
                let label = quoted(&source[i + start.len()..])
                    .and_then(|(_, rest)| quoted(rest.trim_start().strip_prefix(',')?));
                out.extend(label.map(|(l, _)| l.to_owned()));
            }
        }
        out
    }

    #[test]
    fn every_settings_row_has_an_icon() {
        let mut dirs = vec![std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src")];
        let (mut seen, mut without) = (0, Vec::new());
        while let Some(dir) = dirs.pop() {
            for e in std::fs::read_dir(dir).unwrap().flatten() {
                let path = e.path();
                if path.is_dir() {
                    dirs.push(path);
                    continue;
                }
                // this file has the names of the functions in it as text
                if path.extension().is_none_or(|x| x != "rs") || path.ends_with("row_icons.rs") {
                    continue;
                }
                for label in rows_in(&std::fs::read_to_string(&path).unwrap()) {
                    seen += 1;
                    if icon_of(&label).is_none() {
                        without.push(label);
                    }
                }
            }
        }
        assert!(seen > 60, "only {seen} rows found, does the search still work?");
        assert!(without.is_empty(), "rows without a icon: {without:?}");
        assert!(icon_of("Some folder").is_none() && icon_of("Sync Work").is_some());
    }
}
