// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The contact folders.

use super::*;

/// The contact folders below the default one (that one is not in the list, it is
/// the None of `contacts`).
pub async fn contact_folders(api: &impl MailApi) -> Result<Vec<ContactFolder>> {
    let rows = pages(
        api,
        &format!("{API}/contactfolders?$top=100"),
        None,
        MAX_FOLDERS,
    )
    .await
    .context("cannot list contact folders")?;
    Ok(rows
        .iter()
        .filter_map(|f| {
            let id = clean_field(f, "Id", MAX_ID);
            (!id.is_empty()).then(|| ContactFolder {
                id,
                name: clean_field(f, "DisplayName", MAX_TEXT),
                parent_id: clean_field(f, "ParentFolderId", MAX_ID),
            })
        })
        .collect())
}

pub(super) fn folder_name(name: &str) -> Result<String> {
    let name = name.trim();
    if name.is_empty() {
        bail!("{}", lang::tr!("the folder needs a name"));
    }
    if name.chars().count() > MAX_FOLDER_NAME {
        bail!("{}", lang::tr!("the name is too long, at most {n} characters", n = MAX_FOLDER_NAME));
    }
    if name.chars().any(char::is_control) {
        bail!("{}", lang::tr!("the name has characters that can not be in it"));
    }
    Ok(name.to_owned())
}

fn folder_path(id: &str) -> Result<String> {
    check_id(id)?;
    Ok(format!("{API}/contactfolders/{}", encode_segment(id)))
}

/// A new contact folder under Contacts, gives it back with its id.
pub async fn create_contact_folder(api: &impl MailApi, name: &str) -> Result<ContactFolder> {
    let name = folder_name(name)?;
    let answer = api
        .request(req(
            Method::Post,
            format!("{API}/contactfolders"),
            Some(json!({ "DisplayName": name })),
        ))
        .await
        .context("cannot make the contact folder")?;
    let id = answer
        .as_ref()
        .map(|v| clean_field(v, "Id", MAX_ID))
        .unwrap_or_default();
    if id.is_empty() {
        bail!("the server made the folder but gave no id back");
    }
    let parent_id = answer
        .as_ref()
        .map(|v| clean_field(v, "ParentFolderId", MAX_ID))
        .unwrap_or_default();
    Ok(ContactFolder { id, name, parent_id })
}

pub async fn rename_contact_folder(api: &impl MailApi, id: &str, name: &str) -> Result<()> {
    let name = folder_name(name)?;
    api.request(req(
        Method::Patch,
        folder_path(id)?,
        Some(json!({ "DisplayName": name })),
    ))
    .await
    .context("cannot rename the contact folder")?;
    Ok(())
}

/// Deletes the folder with the contacts in it.
pub async fn delete_contact_folder(api: &impl MailApi, id: &str) -> Result<()> {
    api.request(req(Method::Delete, folder_path(id)?, None))
        .await
        .context("cannot delete the contact folder")?;
    Ok(())
}
