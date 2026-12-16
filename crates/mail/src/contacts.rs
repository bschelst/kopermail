// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Personal contacts: list, folders, create / change / delete, and vCard and csv for
//! import and export.

mod vcard;
mod csv;
mod folders;

pub use vcard::{from_vcard, to_vcard};
pub use csv::to_csv;
pub use folders::{contact_folders, create_contact_folder, delete_contact_folder, rename_contact_folder};

use anyhow::{Context, Result, bail};
use serde_json::{Value, json};
use session::Method;

use crate::actions::req;
use crate::api::MailApi;
use crate::compose::bare_address;
use crate::parse::{clean, clean_field, clean_list, field};
use crate::sync::{API, encode_segment, pages};

const MAX_TEXT: usize = 500;
const MAX_ID: usize = 2048;
const MAX_CONTACTS: usize = 5000;
const MAX_FOLDERS: usize = 500;
/// outlook keeps 3 mail addresses on a contact
const MAX_EMAILS: usize = 3;
const MAX_PHONES: usize = 10;
const MAX_CATEGORIES: usize = 50;
const MAX_PHONE_LEN: usize = 64;
/// a vcard file bigger than this is not an address book
pub const MAX_VCARD_BYTES: usize = 4 * 1024 * 1024;

/// no phone fields here: the beta api names them Phones, v2.0 BusinessPhones and so on,
/// and a name the server does not know refuses the whole list
const CONTACT_FIELDS: &str = "DisplayName,FileAs,GivenName,Surname,EmailAddresses,CompanyName,JobTitle,Department,Categories,ParentFolderId";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PhoneKind {
    #[default]
    Business,
    Home,
    Mobile,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Phone {
    pub kind: PhoneKind,
    pub number: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Contact {
    pub id: String,
    pub display_name: String,
    pub given_name: String,
    pub surname: String,
    pub emails: Vec<String>,
    pub phones: Vec<Phone>,
    pub company: String,
    pub job_title: String,
    pub department: String,
    pub categories: Vec<String>,
    pub folder_id: String,
}

/// What goes to the server on create and update, and what a vCard import gives.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct NewContact {
    pub display_name: String,
    pub given_name: String,
    pub surname: String,
    pub emails: Vec<String>,
    pub phones: Vec<Phone>,
    pub company: String,
    pub job_title: String,
    pub department: String,
    pub categories: Vec<String>,
}

impl From<&Contact> for NewContact {
    fn from(c: &Contact) -> Self {
        Self {
            display_name: c.display_name.clone(),
            given_name: c.given_name.clone(),
            surname: c.surname.clone(),
            emails: c.emails.clone(),
            phones: c.phones.clone(),
            company: c.company.clone(),
            job_title: c.job_title.clone(),
            department: c.department.clone(),
            categories: c.categories.clone(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ContactFolder {
    pub id: String,
    pub name: String,
    pub parent_id: String,
}

fn phones_of(c: &Value) -> Vec<Phone> {
    let list = |key, kind| {
        clean_list(c, key, MAX_PHONE_LEN, MAX_PHONES)
            .into_iter()
            .map(move |number| Phone { kind, number })
    };
    let mobile = Some(clean_field(c, "MobilePhone1", MAX_PHONE_LEN))
        .filter(|m| !m.trim().is_empty())
        .map(|number| Phone {
            kind: PhoneKind::Mobile,
            number,
        });
    // the beta form: a list of { Type, Number }
    let typed = field(c, "Phones")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|ph| {
            let number = clean_field(ph, "Number", MAX_PHONE_LEN);
            if number.trim().is_empty() {
                return None;
            }
            let kind = match clean_field(ph, "Type", 32).to_ascii_lowercase().as_str() {
                "home" => PhoneKind::Home,
                "mobile" => PhoneKind::Mobile,
                _ => PhoneKind::Business,
            };
            Some(Phone { kind, number })
        })
        .collect::<Vec<_>>();
    list("BusinessPhones", PhoneKind::Business)
        .chain(list("HomePhones", PhoneKind::Home))
        .chain(mobile)
        .chain(typed)
        .take(MAX_PHONES)
        .collect()
}

/// The name to show. A contact can have a empty DisplayName (made by another program, or
/// a person who left the company), then the other places where a name can be.
fn name_of(c: &Value) -> String {
    let get = |key| clean_field(c, key, MAX_TEXT).trim().to_owned();
    let both = || format!("{} {}", get("GivenName"), get("Surname")).trim().to_owned();
    let from_mail = || {
        let list = field(c, "EmailAddresses").and_then(Value::as_array);
        let first = |key| {
            list.into_iter().flatten().map(|e| clean_field(e, key, MAX_TEXT).trim().to_owned()).find(|n| !n.is_empty())
        };
        first("Name").or_else(|| first("Address")).unwrap_or_default()
    };
    [get("DisplayName"), both(), get("FileAs"), from_mail()].into_iter().find(|n| !n.is_empty()).unwrap_or_default()
}

pub(crate) fn parse_contact(c: &Value) -> Option<Contact> {
    let id = clean_field(c, "Id", MAX_ID);
    if id.is_empty() {
        return None;
    }
    let emails = field(c, "EmailAddresses")
        .and_then(Value::as_array)
        .map(|l| {
            l.iter()
                .map(|e| clean_field(e, "Address", MAX_TEXT))
                .filter(|a| !a.is_empty())
                .take(MAX_EMAILS * 2)
                .collect()
        })
        .unwrap_or_default();
    Some(Contact {
        id,
        display_name: name_of(c),
        given_name: clean_field(c, "GivenName", MAX_TEXT),
        surname: clean_field(c, "Surname", MAX_TEXT),
        emails,
        phones: phones_of(c),
        company: clean_field(c, "CompanyName", MAX_TEXT),
        job_title: clean_field(c, "JobTitle", MAX_TEXT),
        department: clean_field(c, "Department", MAX_TEXT),
        categories: clean_list(c, "Categories", MAX_TEXT, MAX_CATEGORIES),
        folder_id: clean_field(c, "ParentFolderId", MAX_ID),
    })
}

fn check_id(id: &str) -> Result<()> {
    if id.trim().is_empty() || id.len() > MAX_ID || id.chars().any(char::is_control) {
        bail!("not a valid id");
    }
    Ok(())
}

fn contacts_base(folder: Option<&str>) -> Result<String> {
    Ok(match folder {
        Some(f) => {
            check_id(f)?;
            format!("{API}/contactfolders/{}/contacts", encode_segment(f))
        }
        None => format!("{API}/contacts"),
    })
}

/// All contacts of a folder, None is the default Contacts folder. At most 5000.
pub async fn contacts(api: &impl MailApi, folder: Option<&str>) -> Result<Vec<Contact>> {
    let base = contacts_base(folder)?;
    // the server refused the first form with a 400 on some tenants. Simpler forms
    // after it: no sort and a smaller page, then also no field list.
    let tries = [
        format!("{base}?$top=500&$select={CONTACT_FIELDS}&$orderby=DisplayName"),
        format!("{base}?$top=100&$select={CONTACT_FIELDS}"),
        format!("{base}?$top=100"),
    ];
    let mut last = None;
    for path in &tries {
        match pages(api, path, None, MAX_CONTACTS).await {
            Ok(rows) => return Ok(rows.iter().filter_map(parse_contact).collect()),
            Err(e) if crate::api::http_status(&e) == Some(400) => {
                tracing::warn!("contacts list refused, trying a simpler one: {e:#}");
                last = Some(e);
            }
            Err(e) => return Err(e).context("cannot list contacts"),
        }
    }
    Err(last.unwrap_or_else(|| anyhow::anyhow!("no answer"))).context("cannot list contacts")
}

/// the longest folder name we send, outlook itself stops a bit later
const MAX_FOLDER_NAME: usize = 120;

/// fields the server sets itself, a new contact can not have them
const SERVER_FIELDS: [&str; 5] = [
    "Id",
    "ChangeKey",
    "ParentFolderId",
    "CreatedDateTime",
    "LastModifiedDateTime",
];

/// The contact as it can be sent again: every field it has, without the ones the
/// server owns and without the odata notes.
fn copy_of(full: &Value) -> Result<Value> {
    let Some(obj) = full.as_object() else {
        bail!("the server gave no contact back");
    };
    let copy: serde_json::Map<String, Value> = obj
        .iter()
        .filter(|(k, _)| !SERVER_FIELDS.contains(&k.as_str()) && !k.contains("@odata"))
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    if copy.is_empty() {
        bail!("the contact has no fields to copy");
    }
    Ok(Value::Object(copy))
}

/// What a move did: the new id, and false when the photo could not come along.
#[derive(Debug, Clone)]
pub struct Moved {
    pub id: String,
    pub photo_kept: bool,
}

/// the type of a picture from its first bytes, only the ones a photo can be
fn image_type(bytes: &[u8]) -> Option<&'static str> {
    match bytes {
        [0xFF, 0xD8, 0xFF, ..] => Some("image/jpeg"),
        [0x89, b'P', b'N', b'G', ..] => Some("image/png"),
        [b'G', b'I', b'F', b'8', ..] => Some("image/gif"),
        _ => None,
    }
}

/// The photo of a contact as base64 and its type, None: it has none.
async fn contact_photo(api: &impl MailApi, id: &str) -> Result<Option<session::ImageBody>> {
    use base64::Engine as _;
    let path = format!("{}/photo/$value", contact_path(id)?);
    let data = match api.raw(session::FetchRequest::get_binary(path)).await {
        Ok(d) => d,
        // 404: no photo, that is fine
        Err(e) if crate::api::http_status(&e) == Some(404) => return Ok(None),
        Err(e) => return Err(e).context("cannot read the photo"),
    };
    let head = base64::engine::general_purpose::STANDARD
        .decode(data.get(..16).unwrap_or(&data))
        .unwrap_or_default();
    let Some(kind) = image_type(&head) else {
        bail!("the photo is not a picture we know");
    };
    Ok(Some(session::ImageBody {
        data,
        content_type: kind.to_owned(),
    }))
}

async fn put_contact_photo(api: &impl MailApi, id: &str, img: session::ImageBody) -> Result<()> {
    let req = session::FetchRequest {
        method: Method::Put,
        image: Some(img),
        ..session::FetchRequest::get(format!("{}/photo/$value", contact_path(id)?))
    };
    api.raw(req).await.context("cannot put the photo")?;
    Ok(())
}

/// Moves a contact to another folder, None is the default Contacts folder. The api
/// has no move for contacts: the full contact is made again in the target, its photo
/// put on it, and the old one goes only when the contact itself was made.
pub async fn move_contact(api: &impl MailApi, id: &str, target: Option<&str>) -> Result<Moved> {
    let full = api
        .request(req(Method::Get, contact_path(id)?, None))
        .await
        .context("cannot read the contact")?
        .context("the server gave no contact back")?;
    let body = copy_of(&full)?;
    let answer = api
        .request(req(Method::Post, contacts_base(target)?, Some(body)))
        .await
        .context("cannot make the contact in the other folder")?;
    let new_id = answer
        .as_ref()
        .map(|v| clean_field(v, "Id", MAX_ID))
        .unwrap_or_default();
    if new_id.is_empty() {
        bail!("the server made the copy but gave no id back, the original stays");
    }
    // the photo is apart from the fields, a failure there does not stop the move
    let photo_kept = match contact_photo(api, id).await {
        Ok(None) => true,
        Ok(Some(img)) => match put_contact_photo(api, &new_id, img).await {
            Ok(()) => true,
            Err(e) => {
                tracing::warn!("contact photo not copied: {e:#}");
                false
            }
        },
        Err(e) => {
            tracing::warn!("contact photo not read: {e:#}");
            false
        }
    };
    // only now the old one: a failure before this leaves the contact where it was
    delete_contact(api, id)
        .await
        .context("the contact is copied, but the old one could not be removed")?;
    Ok(Moved {
        id: new_id,
        photo_kept,
    })
}

fn short(s: &str, what: &str) -> Result<String> {
    let s = s.trim();
    if s.chars().count() > MAX_TEXT {
        bail!("{what} is too long, at most {MAX_TEXT} characters");
    }
    Ok(clean(s, MAX_TEXT))
}

fn phone_number(p: &str) -> Result<String> {
    let p = p.trim();
    let ok = p.chars().count() <= MAX_PHONE_LEN
        && p.chars().any(|c| c.is_ascii_digit())
        && p.chars().all(|c| {
            c.is_ascii_digit()
                || matches!(c, ' ' | '+' | '-' | '(' | ')' | '.' | '/' | 'x' | '#' | '*')
        });
    if !ok {
        bail!("not a valid phone number: {}", clean(p, 40));
    }
    Ok(p.to_owned())
}

pub(crate) fn contact_json(c: &NewContact) -> Result<Value> {
    let given = short(&c.given_name, "the first name")?;
    let surname = short(&c.surname, "the last name")?;
    let mut display = short(&c.display_name, "the name")?;
    if display.is_empty() {
        display = format!("{given} {surname}").trim().to_owned();
    }
    let emails = c
        .emails
        .iter()
        .filter(|e| !e.trim().is_empty())
        .map(|e| {
            bare_address(e)
                .map(str::to_owned)
                .with_context(|| format!("not a valid address: {}", clean(e, 100)))
        })
        .collect::<Result<Vec<_>>>()?;
    if emails.len() > MAX_EMAILS {
        bail!("at most {MAX_EMAILS} mail addresses");
    }
    if display.is_empty() && emails.is_empty() {
        bail!("a contact needs a name or a mail address");
    }
    if c.phones.len() > MAX_PHONES || c.categories.len() > MAX_CATEGORIES {
        bail!("too many phone numbers or categories");
    }
    let mut business = Vec::new();
    let mut home = Vec::new();
    let mut mobile = String::new();
    for p in c.phones.iter().filter(|p| !p.number.trim().is_empty()) {
        let n = phone_number(&p.number)?;
        match p.kind {
            PhoneKind::Business => business.push(n),
            PhoneKind::Home => home.push(n),
            // only one mobile field, an extra one goes with the home numbers
            PhoneKind::Mobile if mobile.is_empty() => mobile = n,
            PhoneKind::Mobile => home.push(n),
        }
    }
    let categories: Vec<String> = c
        .categories
        .iter()
        .map(|s| clean(s.trim(), MAX_TEXT))
        .filter(|s| !s.is_empty())
        .collect();
    Ok(json!({
        "DisplayName": display,
        "GivenName": given,
        "Surname": surname,
        "EmailAddresses": emails.iter().map(|a| json!({"Address": a, "Name": display})).collect::<Vec<_>>(),
        "BusinessPhones": business,
        "HomePhones": home,
        "MobilePhone1": mobile,
        "CompanyName": short(&c.company, "the company")?,
        "JobTitle": short(&c.job_title, "the job title")?,
        "Department": short(&c.department, "the department")?,
        "Categories": categories,
    }))
}

/// The object without its empty texts and empty lists.
fn without_empty(v: Value) -> Value {
    match v {
        Value::Object(map) => Value::Object(
            map.into_iter()
                .filter(|(_, x)| match x {
                    Value::String(s) => !s.is_empty(),
                    Value::Array(a) => !a.is_empty(),
                    _ => true,
                })
                .collect(),
        ),
        other => other,
    }
}

/// Gives the id of the new contact.
pub async fn create_contact(
    api: &impl MailApi,
    c: &NewContact,
    folder: Option<&str>,
) -> Result<String> {
    // a new one: only the fields that have something, exchange chokes on some empty ones
    let body = without_empty(contact_json(c)?);
    let answer = api
        .request(req(Method::Post, contacts_base(folder)?, Some(body)))
        .await?;
    let id = answer
        .as_ref()
        .map(|v| clean_field(v, "Id", MAX_ID))
        .unwrap_or_default();
    if id.is_empty() {
        bail!("the server made the contact but gave no id back");
    }
    Ok(id)
}

fn contact_path(id: &str) -> Result<String> {
    check_id(id)?;
    Ok(format!("{API}/contacts/{}", encode_segment(id)))
}

pub async fn update_contact(api: &impl MailApi, id: &str, c: &NewContact) -> Result<()> {
    let body = contact_json(c)?;
    api.request(req(Method::Patch, contact_path(id)?, Some(body)))
        .await?;
    Ok(())
}

pub async fn delete_contact(api: &impl MailApi, id: &str) -> Result<()> {
    api.request(req(Method::Delete, contact_path(id)?, None))
        .await?;
    Ok(())
}

// ---------- vcard

// ---------- csv

#[cfg(test)]
mod tests;
