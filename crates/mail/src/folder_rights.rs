// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Who can open a folder: the permissions of a folder of a personal outlook.com account.
//! Only reading. A change sends the whole list back (UpdateFolder replaces it), so first
//! we need to be sure what the server tells us.

use anyhow::{Context, Result, bail};
use serde_json::Value;

use crate::api::MailApi;
use crate::{owa, owa_calls};

/// a name from the server is not longer then this on the screen
const MAX_TEXT: usize = 120;

/// One line of the list: who, and what they may do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FolderRight {
    pub who: Who,
    /// the level as exchange calls it ("None", "Reviewer", "Editor", "Custom")
    pub level: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Who {
    /// everybody with no line of their own
    Default,
    /// people who are not signed in
    Anonymous,
    Person { name: String, address: String },
}

impl FolderRight {
    /// Nobody gets in with this one.
    pub fn is_none(&self) -> bool {
        self.level == "None"
    }
}

/// The permissions of one folder, in the order of the server.
pub async fn folder_rights(api: &impl MailApi, folder: &str) -> Result<Vec<FolderRight>> {
    if !api.personal() {
        bail!("only for a personal outlook.com account for now");
    }
    let answer = owa_calls::call(api, "GetFolder", owa::get_folder_rights(folder)).await?;
    // names of the fields only, never who has the rights
    tracing::info!("folder permissions: answer {}", owa::shape(&answer));
    parse(&answer)
}

fn text(v: &Value) -> String {
    let all = v.as_str().unwrap_or_default().trim();
    all.chars().filter(|c| !c.is_control()).take(MAX_TEXT).collect()
}

fn parse(answer: &Value) -> Result<Vec<FolderRight>> {
    // an empty list means "shared with nobody", a missing one that we do not know it
    let list = answer
        .pointer("/Folders/0/PermissionSet/Permissions")
        .and_then(Value::as_array)
        .context("the server sent no permissions for this folder")?;
    list.iter().map(one).collect()
}

fn one(v: &Value) -> Result<FolderRight> {
    let user = &v["UserId"];
    let who = match user["DistinguishedUser"].as_str() {
        Some("Default") => Who::Default,
        Some("Anonymous") => Who::Anonymous,
        _ => {
            let (name, address) = (text(&user["DisplayName"]), text(&user["PrimarySmtpAddress"]));
            if name.is_empty() && address.is_empty() {
                bail!("a permission without a person");
            }
            Who::Person { name, address }
        }
    };
    let level = text(&v["PermissionLevel"]);
    if level.is_empty() {
        bail!("a permission without a level");
    }
    Ok(FolderRight { who, level })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn answer(list: Value) -> Value {
        json!({ "Folders": [{ "PermissionSet": { "Permissions": list } }] })
    }

    #[test]
    fn reads_default_anonymous_and_people() {
        let got = parse(&answer(json!([
            { "UserId": { "DistinguishedUser": "Default" }, "PermissionLevel": "None" },
            { "UserId": { "DistinguishedUser": "Anonymous" }, "PermissionLevel": "None" },
            { "UserId": { "DisplayName": "Ann\n Peeters", "PrimarySmtpAddress": "ann@example.com" },
              "PermissionLevel": "Reviewer" },
        ])))
        .unwrap();
        assert_eq!(got.len(), 3);
        assert_eq!(got[0].who, Who::Default);
        assert!(got[0].is_none() && got[1].is_none() && !got[2].is_none());
        assert_eq!(
            got[2].who,
            Who::Person { name: "Ann Peeters".into(), address: "ann@example.com".into() }
        );
    }

    #[test]
    fn an_empty_list_is_not_a_missing_one() {
        assert!(parse(&answer(json!([]))).unwrap().is_empty());
        assert!(parse(&json!({ "Folders": [{}] })).is_err());
        assert!(parse(&json!({})).is_err());
    }

    #[test]
    fn half_a_line_is_a_error_not_a_guess() {
        assert!(parse(&answer(json!([{ "UserId": {}, "PermissionLevel": "Editor" }]))).is_err());
        assert!(parse(&answer(json!([{ "UserId": { "DistinguishedUser": "Default" } }]))).is_err());
    }
}
