// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The short help that shows when the mouse rests on a button. All texts in one table,
//! found by the label of the button.

use lang::tk;

/// (button label, what it does)
const TIPS: &[(&str, &str)] = &[
    ("New mail", tk!("Write a new mail")),
    ("Delete", tk!("Move the selected mail to Deleted Items")),
    ("Archive", tk!("Move the selected mail to the Archive folder")),
    (
        "Report",
        tk!("Report junk or phishing, or mark a mail as not junk"),
    ),
    ("Sweep", tk!("Clean up all mail from this sender in this folder")),
    ("Move to", tk!("Move the selected mail to another folder")),
    ("Reply", tk!("Answer the sender")),
    ("Reply all", tk!("Answer the sender and everybody on To and Cc")),
    ("Forward", tk!("Send this mail on to somebody else")),
    ("Unread", tk!("Mark the mail as read or unread")),
    ("Read", tk!("Mark the mail as read or unread")),
    ("Categorize", tk!("Give the mail a color category")),
    ("Flag", tk!("Flag the mail to follow up on it")),
    ("Pin", tk!("Keep the mail at the top of the list")),
    ("Snooze", tk!("Hide the mail until later, it comes back unread")),
    ("Sync", tk!("Get new mail from the server now")),
    (
        "Reading pane",
        tk!("Where the mail you read is shown: right, below or off"),
    ),
    (
        "Conversations",
        tk!("Group mails of the same conversation in one row"),
    ),
    ("Focused Inbox", tk!("Split the inbox in Focused and Other")),
    ("Compact", tk!("Show more mails, with less space between them")),
    ("View settings", tk!("All settings for how mail looks")),
    ("Settings", tk!("All settings of the app")),
    ("Help", tk!("Keyboard shortcuts and help")),
    ("Quick steps", tk!("Actions you use often in one click")),
    ("Mark all as read", tk!("Mark every mail in this folder as read")),
    ("New event", tk!("Plan a meeting or an appointment")),
    ("Day", tk!("Show one day")),
    ("Work week", tk!("Show monday to friday")),
    ("Week", tk!("Show the whole week")),
    ("Month", tk!("Show the whole month")),
    ("Refresh", tk!("Load this view from the server again")),
    ("Today", tk!("Go back to today")),
    ("Preview", tk!("See the mail like the receiver will")),
    ("Save draft", tk!("Keep the mail in Drafts without sending it")),
    ("Discard", tk!("Throw this mail away")),
    ("Send", tk!("Send the mail")),
    ("Attach file", tk!("Add a file from your computer")),
    ("Link", tk!("Add a link to a web page or a mail address")),
    ("Signature", tk!("Put one of your signatures in the mail")),
    ("Templates", tk!("Start from a saved text")),
    ("Pictures", tk!("Put a picture in the text")),
    ("Table", tk!("Put a table in the text")),
];

/// The help text for a button label, None when there is none (yet).
pub fn tip(label: &str) -> Option<&'static str> {
    // the button can have its label in an other language already
    TIPS.iter().find(|(l, _)| *l == label || lang::text(l) == label).map(|(_, t)| lang::text(t))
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
