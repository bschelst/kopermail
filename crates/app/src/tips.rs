// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The short help that shows when the mouse rests on a button. All texts in one table,
//! found by the label of the button.

use lang::tk;

/// (button label, what it does)
const TIPS: &[(&str, &str)] = &[
    (tk!("New mail"), tk!("Write a new mail")),
    (tk!("Delete"), tk!("Move the selected mail to Deleted Items")),
    (tk!("Archive"), tk!("Move the selected mail to the Archive folder")),
    (
        tk!("Report"),
        tk!("Report junk or phishing, or mark a mail as not junk"),
    ),
    (tk!("Sweep"), tk!("Clean up all mail from this sender in this folder")),
    (tk!("Move to"), tk!("Move the selected mail to another folder")),
    (tk!("Reply"), tk!("Answer the sender")),
    (tk!("Reply all"), tk!("Answer the sender and everybody on To and Cc")),
    (tk!("Forward"), tk!("Send this mail on to somebody else")),
    (tk!("Unread"), tk!("Mark the mail as read or unread")),
    (tk!("Read"), tk!("Mark the mail as read or unread")),
    (tk!("Categorize"), tk!("Give the mail a color category")),
    (tk!("Flag"), tk!("Flag the mail to follow up on it")),
    (tk!("Pin"), tk!("Keep the mail at the top of the list")),
    (tk!("Snooze"), tk!("Hide the mail until later, it comes back unread")),
    (tk!("Sync"), tk!("Get new mail from the server now")),
    (
        tk!("Reading pane"),
        tk!("Where the mail you read is shown: right, below or off"),
    ),
    (
        tk!("Conversations"),
        tk!("Group mails of the same conversation in one row"),
    ),
    (tk!("Focused Inbox"), tk!("Split the inbox in Focused and Other")),
    (tk!("Compact"), tk!("Show more mails, with less space between them")),
    (tk!("View settings"), tk!("All settings for how mail looks")),
    (tk!("Settings"), tk!("All settings of the app")),
    (tk!("Help"), tk!("Keyboard shortcuts and help")),
    (tk!("Quick steps"), tk!("Actions you use often in one click")),
    (tk!("Mark all as read"), tk!("Mark every mail in this folder as read")),
    (tk!("New event"), tk!("Plan a meeting or an appointment")),
    (tk!("Day"), tk!("Show one day")),
    (tk!("Work week"), tk!("Show monday to friday")),
    (tk!("Week"), tk!("Show the whole week")),
    (tk!("Month"), tk!("Show the whole month")),
    (tk!("Refresh"), tk!("Load this view from the server again")),
    (tk!("Today"), tk!("Go back to today")),
    (tk!("Preview"), tk!("See the mail like the receiver will")),
    (tk!("Save draft"), tk!("Keep the mail in Drafts without sending it")),
    (tk!("Discard"), tk!("Throw this mail away")),
    (tk!("Send"), tk!("Send the mail")),
    (tk!("Attach file"), tk!("Add a file from your computer")),
    (tk!("Link"), tk!("Add a link to a web page or a mail address")),
    (tk!("Signature"), tk!("Put one of your signatures in the mail")),
    (tk!("Templates"), tk!("Start from a saved text")),
    (tk!("Pictures"), tk!("Put a picture in the text")),
    (tk!("Table"), tk!("Put a table in the text")),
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
