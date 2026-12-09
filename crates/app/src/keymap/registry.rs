// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! All commands that have a key: a fixed id (that one goes in the settings file), a
//! name for people, a group and the keys it has out of the box. The defaults here are
//! the keys the app always had, a test holds them to that.

use gpui::Action;

use crate::editor as ed;
use crate::views::shell as sh;

/// where a command shows on the shortcuts page
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Group {
    Mail,
    Navigate,
    Modules,
    App,
    Editor,
}

impl Group {
    pub const ALL: [Group; 5] = [
        Group::Mail,
        Group::Navigate,
        Group::Modules,
        Group::App,
        Group::Editor,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Group::Mail => "Mail",
            Group::Navigate => "Move around",
            Group::Modules => "Modules",
            Group::App => "General",
            Group::Editor => "Writing a mail",
        }
    }
}

/// the key context of the main window
pub const MAIL: &str = "Mail";
/// the key context of the mail editor
pub const EDITOR: &str = "RichEditor";

pub struct Command {
    pub id: &'static str,
    pub label: &'static str,
    pub group: Group,
    /// key context, also the context of the gpui binding
    pub context: &'static str,
    pub defaults: &'static [&'static str],
    /// the basic keys of typing (arrows, enter...) stay as they are, only shown
    pub fixed: bool,
    /// something you can not take back: never one single key without a modifier
    pub destructive: bool,
    /// in a popup this key does nothing, see modal.rs
    pub masked_in_popup: bool,
    pub make: fn() -> Box<dyn Action>,
}

fn mk<A: Action + Default>() -> Box<dyn Action> {
    Box::new(A::default())
}

const fn cmd(
    id: &'static str,
    label: &'static str,
    group: Group,
    context: &'static str,
    defaults: &'static [&'static str],
    make: fn() -> Box<dyn Action>,
) -> Command {
    Command {
        id,
        label,
        group,
        context,
        defaults,
        fixed: false,
        destructive: false,
        masked_in_popup: false,
        make,
    }
}

/// a mail list key: also muted in a popup
const fn ml(
    id: &'static str,
    label: &'static str,
    group: Group,
    defaults: &'static [&'static str],
    make: fn() -> Box<dyn Action>,
) -> Command {
    Command {
        masked_in_popup: true,
        ..cmd(id, label, group, MAIL, defaults, make)
    }
}

const fn edit(
    id: &'static str,
    label: &'static str,
    defaults: &'static [&'static str],
    make: fn() -> Box<dyn Action>,
) -> Command {
    cmd(id, label, Group::Editor, EDITOR, defaults, make)
}

/// typing keys of the editor, shown in the overview but not changable
const fn fixed(
    id: &'static str,
    label: &'static str,
    defaults: &'static [&'static str],
    make: fn() -> Box<dyn Action>,
) -> Command {
    Command {
        fixed: true,
        ..edit(id, label, defaults, make)
    }
}

use Group as G;

pub static COMMANDS: &[Command] = &[
    // the mail list, close to outlook desktop
    ml("mail.new", "New mail", G::Mail, &["ctrl-n"], mk::<sh::NewMail>),
    ml("mail.reply", "Reply", G::Mail, &["ctrl-r"], mk::<sh::Reply>),
    ml("mail.reply_all", "Reply all", G::Mail, &["ctrl-shift-r"], mk::<sh::ReplyAll>),
    ml("mail.forward", "Forward", G::Mail, &["ctrl-f"], mk::<sh::Forward>),
    ml("mail.delete", "Delete", G::Mail, &["delete"], mk::<sh::Delete>),
    Command {
        destructive: true,
        ..ml(
            "mail.delete_permanently",
            "Delete for good",
            G::Mail,
            &["shift-delete"],
            mk::<sh::DeletePermanently>,
        )
    },
    ml("mail.toggle_read", "Mark as read or unread", G::Mail, &["ctrl-q"], mk::<sh::ToggleRead>),
    ml("mail.toggle_flag", "Flag or unflag", G::Mail, &["insert"], mk::<sh::ToggleFlag>),
    ml("mail.archive", "Archive", G::Mail, &["backspace"], mk::<sh::Archive>),
    ml("mail.next", "Next mail", G::Navigate, &["down"], mk::<sh::NextMessage>),
    ml("mail.prev", "Previous mail", G::Navigate, &["up"], mk::<sh::PrevMessage>),
    ml("app.sync", "Send and receive", G::App, &["f9"], mk::<sh::SyncNow>),
    ml("mail.find", "Find in the mail", G::Navigate, &["f4"], mk::<sh::FindInMail>),
    ml("app.search", "Search", G::Navigate, &["ctrl-e"], mk::<sh::FocusSearch>),
    ml("app.jump", "Quick jump (mail, folder, person, setting)", G::Navigate, &["secondary-k"], mk::<sh::QuickJump>),
    ml("mail.copy_text", "Copy text of the mail", G::Mail, &["secondary-c"], mk::<sh::CopyMailText>),
    ml("mail.select_all_text", "Select all text of the mail", G::Mail, &["secondary-a"], mk::<sh::SelectAllMailText>),
    cmd("mail.print", "Print", G::Mail, MAIL, &["secondary-p"], mk::<sh::PrintMail>),
    cmd("go.mail", "Go to Mail", G::Modules, MAIL, &["ctrl-1"], mk::<sh::Module1>),
    cmd("go.calendar", "Go to Calendar", G::Modules, MAIL, &["ctrl-2"], mk::<sh::Module2>),
    cmd("go.people", "Go to People", G::Modules, MAIL, &["ctrl-3"], mk::<sh::Module3>),
    cmd("go.todo", "Go to To Do", G::Modules, MAIL, &["ctrl-4"], mk::<sh::Module4>),
    cmd("go.org", "Go to Org", G::Modules, MAIL, &["ctrl-5"], mk::<sh::Module5>),
    cmd("go.onedrive", "Go to OneDrive", G::Modules, MAIL, &["ctrl-6"], mk::<sh::Module6>),
    cmd("go.stats", "Go to Statistics", G::Modules, MAIL, &["ctrl-7"], mk::<sh::Module7>),
    cmd("app.shortcuts", "Show keyboard shortcuts", G::App, MAIL, &["f1"], mk::<sh::ShowShortcuts>),
    // account groups: no key out of the box
    cmd("group.all", "Show all accounts", G::Navigate, MAIL, &[], mk::<sh::GroupAll>),
    cmd("group.next", "Next account group", G::Navigate, MAIL, &[], mk::<sh::GroupNext>),
    cmd("group.prev", "Previous account group", G::Navigate, MAIL, &[], mk::<sh::GroupPrev>),
    cmd("group.1", "Switch to account group 1", G::Navigate, MAIL, &[], mk::<sh::Group1>),
    cmd("group.2", "Switch to account group 2", G::Navigate, MAIL, &[], mk::<sh::Group2>),
    cmd("group.3", "Switch to account group 3", G::Navigate, MAIL, &[], mk::<sh::Group3>),
    cmd("group.4", "Switch to account group 4", G::Navigate, MAIL, &[], mk::<sh::Group4>),
    cmd("group.5", "Switch to account group 5", G::Navigate, MAIL, &[], mk::<sh::Group5>),
    // the mail tabs above the reader, like a browser
    cmd("tab.close", "Close the mail tab", G::Navigate, MAIL, &["ctrl-w"], mk::<sh::CloseMailTab>),
    cmd("tab.next", "Next mail tab", G::Navigate, MAIL, &["ctrl-tab"], mk::<sh::NextMailTab>),
    cmd("tab.prev", "Previous mail tab", G::Navigate, MAIL, &["ctrl-shift-tab"], mk::<sh::PrevMailTab>),
    // the editor, like in outlook. secondary is ctrl, cmd on a mac
    fixed("editor.backspace", "Delete left", &["backspace", "shift-backspace"], mk::<ed::Backspace>),
    fixed("editor.delete", "Delete right", &["delete"], mk::<ed::Delete>),
    edit("editor.delete_word_left", "Delete word left", &["ctrl-backspace", "alt-backspace"], mk::<ed::DeleteWordLeft>),
    edit("editor.delete_word_right", "Delete word right", &["ctrl-delete", "alt-delete"], mk::<ed::DeleteWordRight>),
    fixed("editor.enter", "New line", &["enter", "shift-enter"], mk::<ed::Enter>),
    fixed("editor.tab", "Indent", &["tab"], mk::<ed::Tab>),
    fixed("editor.shift_tab", "Outdent", &["shift-tab"], mk::<ed::ShiftTab>),
    fixed("editor.left", "Left", &["left"], mk::<ed::Left>),
    fixed("editor.right", "Right", &["right"], mk::<ed::Right>),
    fixed("editor.up", "Up", &["up"], mk::<ed::Up>),
    fixed("editor.down", "Down", &["down"], mk::<ed::Down>),
    fixed("editor.select_left", "Select left", &["shift-left"], mk::<ed::SelectLeft>),
    fixed("editor.select_right", "Select right", &["shift-right"], mk::<ed::SelectRight>),
    fixed("editor.select_up", "Select up", &["shift-up"], mk::<ed::SelectUp>),
    fixed("editor.select_down", "Select down", &["shift-down"], mk::<ed::SelectDown>),
    edit("editor.word_left", "Word left", &["ctrl-left", "alt-left"], mk::<ed::WordLeft>),
    edit("editor.word_right", "Word right", &["ctrl-right", "alt-right"], mk::<ed::WordRight>),
    edit("editor.select_word_left", "Select word left", &["ctrl-shift-left", "alt-shift-left"], mk::<ed::SelectWordLeft>),
    edit("editor.select_word_right", "Select word right", &["ctrl-shift-right", "alt-shift-right"], mk::<ed::SelectWordRight>),
    fixed("editor.home", "Start of the line", &["home", "cmd-left"], mk::<ed::Home>),
    fixed("editor.end", "End of the line", &["end", "cmd-right"], mk::<ed::End>),
    fixed("editor.select_home", "Select to start of the line", &["shift-home"], mk::<ed::SelectHome>),
    fixed("editor.select_end", "Select to end of the line", &["shift-end"], mk::<ed::SelectEnd>),
    edit("editor.doc_start", "Start of the text", &["ctrl-home", "cmd-up"], mk::<ed::DocStart>),
    edit("editor.doc_end", "End of the text", &["ctrl-end", "cmd-down"], mk::<ed::DocEnd>),
    edit("editor.select_doc_start", "Select to start of the text", &["ctrl-shift-home"], mk::<ed::SelectDocStart>),
    edit("editor.select_doc_end", "Select to end of the text", &["ctrl-shift-end"], mk::<ed::SelectDocEnd>),
    edit("editor.select_all", "Select all", &["secondary-a"], mk::<ed::SelectAll>),
    edit("editor.copy", "Copy", &["secondary-c"], mk::<ed::Copy>),
    edit("editor.cut", "Cut", &["secondary-x"], mk::<ed::Cut>),
    edit("editor.paste", "Paste", &["secondary-v"], mk::<ed::Paste>),
    edit("editor.undo", "Undo", &["secondary-z"], mk::<ed::Undo>),
    edit("editor.redo", "Redo", &["secondary-shift-z", "secondary-y"], mk::<ed::Redo>),
    edit("editor.bold", "Bold", &["secondary-b"], mk::<ed::Bold>),
    // in the editor Ctrl+K stays a link, like outlook; elsewhere it is Search
    edit("editor.link", "Insert link", &["secondary-k"], mk::<ed::InsertLink>),
    edit("editor.italic", "Italic", &["secondary-i"], mk::<ed::Italic>),
    edit("editor.underline", "Underline", &["secondary-u"], mk::<ed::Underline>),
];

pub fn find(id: &str) -> Option<&'static Command> {
    COMMANDS.iter().find(|c| c.id == id)
}
