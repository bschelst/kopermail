// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The short help that shows when the mouse rests on a button. All texts in one table:
//! a translation later swaps this table, the buttons keep their key (the label).

/// (button label, what it does)
const TIPS: &[(&str, &str)] = &[
    ("New mail", "Write a new mail"),
    ("Delete", "Move the selected mail to Deleted Items"),
    ("Archive", "Move the selected mail to the Archive folder"),
    (
        "Report",
        "Report junk or phishing, or mark a mail as not junk",
    ),
    ("Sweep", "Clean up all mail from this sender in this folder"),
    ("Move to", "Move the selected mail to another folder"),
    ("Reply", "Answer the sender"),
    ("Reply all", "Answer the sender and everybody on To and Cc"),
    ("Forward", "Send this mail on to somebody else"),
    ("Unread", "Mark the mail as read or unread"),
    ("Read", "Mark the mail as read or unread"),
    ("Categorize", "Give the mail a color category"),
    ("Flag", "Flag the mail to follow up on it"),
    ("Pin", "Keep the mail at the top of the list"),
    ("Snooze", "Hide the mail until later, it comes back unread"),
    ("Sync", "Get new mail from the server now"),
    (
        "Reading pane",
        "Where the mail you read is shown: right, below or off",
    ),
    (
        "Conversations",
        "Group mails of the same conversation in one row",
    ),
    ("Focused Inbox", "Split the inbox in Focused and Other"),
    ("Compact", "Show more mails, with less space between them"),
    ("View settings", "All settings for how mail looks"),
    ("Settings", "All settings of the app"),
    ("Help", "Keyboard shortcuts and help"),
    ("Quick steps", "Actions you use often in one click"),
    ("Mark all as read", "Mark every mail in this folder as read"),
    ("New event", "Plan a meeting or an appointment"),
    ("Day", "Show one day"),
    ("Work week", "Show monday to friday"),
    ("Week", "Show the whole week"),
    ("Month", "Show the whole month"),
    ("Refresh", "Load this view from the server again"),
    ("Today", "Go back to today"),
    ("Preview", "See the mail like the receiver will"),
    ("Save draft", "Keep the mail in Drafts without sending it"),
    ("Discard", "Throw this mail away"),
    ("Send", "Send the mail"),
    ("Attach file", "Add a file from your computer"),
    ("Link", "Add a link to a web page or a mail address"),
    ("Signature", "Put one of your signatures in the mail"),
    ("Templates", "Start from a saved text"),
    ("Pictures", "Put a picture in the text"),
    ("Table", "Put a table in the text"),
];

/// The help text for a button label, None when there is none (yet).
pub fn tip(label: &str) -> Option<&'static str> {
    TIPS.iter().find(|(l, _)| *l == label).map(|(_, t)| *t)
}

#[cfg(test)]
mod tests {
    #[test]
    fn every_label_once() {
        let mut seen = std::collections::HashSet::new();
        for (l, t) in super::TIPS {
            assert!(seen.insert(*l), "{l} twice");
            assert!(!t.is_empty());
        }
        assert_eq!(
            super::tip("Archive"),
            Some("Move the selected mail to the Archive folder")
        );
    }
}
