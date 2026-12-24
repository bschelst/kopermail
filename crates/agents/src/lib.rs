// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The assistants of the mail client: command line agents that are started as a
//! process, and chat apis that are asked over http.

mod action;
pub mod assist;
mod capped;
mod cli_models;
mod catalog;
mod chat;
mod invocation;
pub mod newest;
mod parse;
mod profile;
mod runner;
mod template;

pub use action::AgentAction;
pub use catalog::{CliHit, already_installed, scan_clis};
pub use cli_models::{can_list_models, cli_uses_api_ids, list_cli_models};
pub use chat::{
    complete_text, is_plain_http_remote, list_models, list_models_and_families, probe_backend, usable_url,
};
pub use invocation::{
    Invocation, InvocationError, RunPlan, build_invocation, version_check_invocation,
};
pub use parse::{OutputParser, RunEvent};
pub use profile::{AgentBackend, AgentProfile, OutputFormat, valid_model};
pub use runner::{RunOutcome, RunStatus, RunUpdate, probe, run};
pub use template::UnknownPlaceholder;

pub fn new_session_id() -> String {
    uuid::Uuid::new_v4().to_string()
}
