// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

/// How one run of a command line agent starts: the folder it works in and the
/// switches that come after the command of its profile.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AgentAction {
    /// folder the agent runs in, a leading `~` is the home folder
    pub working_dir: String,
    /// extra switches, split like a shell does (quotes keep spaces together)
    pub extra_args: String,
}
