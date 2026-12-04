// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Personal contacts: list, folders, create / change / delete, and vCard and csv for
//! import and export.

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
const CONTACT_FIELDS: &str = "DisplayName,GivenName,Surname,EmailAddresses,CompanyName,JobTitle,Department,Categories,ParentFolderId";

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
        display_name: clean_field(c, "DisplayName", MAX_TEXT),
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

/// the longest folder name we send, outlook itself stops a bit later
const MAX_FOLDER_NAME: usize = 120;

fn folder_name(name: &str) -> Result<String> {
    let name = name.trim();
    if name.is_empty() {
        bail!("the folder needs a name");
    }
    if name.chars().count() > MAX_FOLDER_NAME {
        bail!("the name is too long, at most {MAX_FOLDER_NAME} characters");
    }
    if name.chars().any(char::is_control) {
        bail!("the name has characters that can not be in it");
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

/// Deletes the folder with the contacts in it.
pub async fn delete_contact_folder(api: &impl MailApi, id: &str) -> Result<()> {
    api.request(req(Method::Delete, folder_path(id)?, None))
        .await
        .context("cannot delete the contact folder")?;
    Ok(())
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

/// RFC 6350 text escapes: \ , ; and newline
fn vescape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            ',' => out.push_str("\\,"),
            ';' => out.push_str("\\;"),
            '\n' => out.push_str("\\n"),
            '\r' => {}
            c if c.is_control() => {}
            c => out.push(c),
        }
    }
    out
}

/// lines longer then 75 octets are folded, the next line starts with a space
fn fold(line: &str, out: &mut String) {
    let mut width = 0;
    for c in line.chars() {
        if width + c.len_utf8() > 75 {
            out.push_str("\r\n ");
            width = 1;
        }
        out.push(c);
        width += c.len_utf8();
    }
    out.push_str("\r\n");
}

pub fn to_vcard(c: &Contact) -> String {
    let mut lines = vec!["BEGIN:VCARD".to_owned(), "VERSION:3.0".to_owned()];
    let fn_name = if c.display_name.trim().is_empty() {
        format!("{} {}", c.given_name, c.surname).trim().to_owned()
    } else {
        c.display_name.clone()
    };
    let fn_name = if fn_name.is_empty() {
        c.emails.first().cloned().unwrap_or_default()
    } else {
        fn_name
    };
    lines.push(format!("FN:{}", vescape(&fn_name)));
    lines.push(format!(
        "N:{};{};;;",
        vescape(&c.surname),
        vescape(&c.given_name)
    ));
    for e in &c.emails {
        lines.push(format!("EMAIL;TYPE=INTERNET:{}", vescape(e)));
    }
    for p in &c.phones {
        let kind = match p.kind {
            PhoneKind::Business => "WORK,VOICE",
            PhoneKind::Home => "HOME,VOICE",
            PhoneKind::Mobile => "CELL",
        };
        lines.push(format!("TEL;TYPE={kind}:{}", vescape(&p.number)));
    }
    if !c.company.is_empty() || !c.department.is_empty() {
        lines.push(format!(
            "ORG:{};{}",
            vescape(&c.company),
            vescape(&c.department)
        ));
    }
    if !c.job_title.is_empty() {
        lines.push(format!("TITLE:{}", vescape(&c.job_title)));
    }
    if !c.categories.is_empty() {
        let cats: Vec<String> = c.categories.iter().map(|s| vescape(s)).collect();
        lines.push(format!("CATEGORIES:{}", cats.join(",")));
    }
    lines.push("END:VCARD".to_owned());
    let mut out = String::new();
    for l in &lines {
        fold(l, &mut out);
    }
    out
}

/// Split on a separator that is not escaped with a backslash.
fn split_unescaped(s: &str, sep: char) -> Vec<String> {
    let mut parts = vec![String::new()];
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            if let Some(n) = chars.next() {
                // keep the escape, vunescape takes it out later
                if let Some(last) = parts.last_mut() {
                    last.push('\\');
                    last.push(n);
                }
            }
        } else if c == sep {
            parts.push(String::new());
        } else if let Some(last) = parts.last_mut() {
            last.push(c);
        }
    }
    parts
}

fn vunescape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            match chars.next() {
                Some('n' | 'N') => out.push(' '),
                Some(n) => out.push(n),
                None => {}
            }
        } else {
            out.push(c);
        }
    }
    clean(out.trim(), MAX_TEXT)
}

/// "item1.TEL;TYPE=CELL:+32 ..." into (TEL, params upper case, value). The colon in a
/// quoted parameter does not count.
fn split_line(line: &str) -> Option<(String, String, &str)> {
    let mut quoted = false;
    let colon = line.char_indices().find_map(|(i, c)| match c {
        '"' => {
            quoted = !quoted;
            None
        }
        ':' if !quoted => Some(i),
        _ => None,
    })?;
    let (head, value) = (&line[..colon], &line[colon + 1..]);
    let (name, params) = head.split_once(';').unwrap_or((head, ""));
    let name = name
        .rsplit('.')
        .next()
        .unwrap_or(name)
        .trim()
        .to_ascii_uppercase();
    Some((name, params.to_ascii_uppercase(), value))
}

fn phone_kind(params: &str) -> PhoneKind {
    // TYPE=CELL, TYPE=cell,voice or the old 2.1 style ;CELL
    let has = |w: &str| {
        params
            .split([';', ',', '='])
            .any(|p| p.trim_matches('"') == w)
    };
    if has("CELL") {
        PhoneKind::Mobile
    } else if has("HOME") {
        PhoneKind::Home
    } else {
        PhoneKind::Business
    }
}

fn apply_line(card: &mut NewContact, name: &str, params: &str, value: &str) {
    match name {
        "FN" => card.display_name = vunescape(value),
        "N" => {
            let parts = split_unescaped(value, ';');
            card.surname = parts.first().map(|s| vunescape(s)).unwrap_or_default();
            card.given_name = parts.get(1).map(|s| vunescape(s)).unwrap_or_default();
        }
        "EMAIL" if card.emails.len() < MAX_EMAILS => {
            let e = vunescape(value);
            if let Some(a) = bare_address(&e) {
                card.emails.push(a.to_owned());
            }
        }
        "TEL" if card.phones.len() < MAX_PHONES => {
            let raw = vunescape(value);
            // tel: uri in 4.0
            let number = raw.strip_prefix("tel:").unwrap_or(&raw);
            if let Ok(number) = phone_number(number) {
                card.phones.push(Phone {
                    kind: phone_kind(params),
                    number,
                });
            }
        }
        "ORG" => {
            let parts = split_unescaped(value, ';');
            card.company = parts.first().map(|s| vunescape(s)).unwrap_or_default();
            card.department = parts.get(1).map(|s| vunescape(s)).unwrap_or_default();
        }
        "TITLE" => card.job_title = vunescape(value),
        _ => {}
    }
}

/// Cards from a .vcf file, several in one file is fine. Only FN, N, EMAIL, TEL, ORG
/// and TITLE are read. A card without name and without mail is skipped.
pub fn from_vcard(text: &str) -> Vec<NewContact> {
    if text.len() > MAX_VCARD_BYTES {
        tracing::warn!("vcard file too big, nothing read");
        return Vec::new();
    }
    // unfold first: a line that starts with a space or tab goes on the line before
    let unfolded = text
        .replace("\r\n", "\n")
        .replace('\r', "\n")
        .replace("\n ", "")
        .replace("\n\t", "");
    let mut cards = Vec::new();
    let mut current: Option<NewContact> = None;
    for line in unfolded.lines() {
        let Some((name, params, value)) = split_line(line) else {
            continue;
        };
        match (name.as_str(), value.trim().to_ascii_uppercase().as_str()) {
            ("BEGIN", "VCARD") => current = Some(NewContact::default()),
            ("END", "VCARD") => {
                if let Some(c) = current.take()
                    && (!c.display_name.is_empty()
                        || !c.given_name.is_empty()
                        || !c.surname.is_empty()
                        || !c.emails.is_empty())
                {
                    cards.push(c);
                    if cards.len() >= MAX_CONTACTS {
                        break;
                    }
                }
            }
            _ => {
                if let Some(c) = current.as_mut() {
                    apply_line(c, &name, &params, value);
                }
            }
        }
    }
    cards
}

// ---------- csv

/// A cell that a spreadsheet would run as formula gets a ' in front.
fn csv_cell(s: &str) -> String {
    let s: String = s
        .chars()
        .filter(|c| !c.is_control() || *c == '\n')
        .collect();
    let s = if s.starts_with(['=', '+', '-', '@', '\t', '\r']) {
        format!("'{s}")
    } else {
        s
    };
    if s.contains([',', '"', '\n', '\r']) || s.starts_with(' ') || s.ends_with(' ') {
        format!("\"{}\"", s.replace('"', "\"\""))
    } else {
        s
    }
}

/// Columns like the outlook csv export, so it imports back in outlook and in excel.
pub fn to_csv(list: &[Contact]) -> String {
    const HEADER: [&str; 13] = [
        "Display Name",
        "First Name",
        "Last Name",
        "E-mail Address",
        "E-mail 2 Address",
        "E-mail 3 Address",
        "Business Phone",
        "Home Phone",
        "Mobile Phone",
        "Company",
        "Job Title",
        "Department",
        "Categories",
    ];
    let mut out = HEADER.join(",");
    out.push_str("\r\n");
    for c in list {
        let email = |i: usize| c.emails.get(i).cloned().unwrap_or_default();
        let phone = |k: PhoneKind| {
            c.phones
                .iter()
                .find(|p| p.kind == k)
                .map(|p| p.number.clone())
                .unwrap_or_default()
        };
        let row = [
            c.display_name.clone(),
            c.given_name.clone(),
            c.surname.clone(),
            email(0),
            email(1),
            email(2),
            phone(PhoneKind::Business),
            phone(PhoneKind::Home),
            phone(PhoneKind::Mobile),
            c.company.clone(),
            c.job_title.clone(),
            c.department.clone(),
            c.categories.join(";"),
        ];
        let cells: Vec<String> = row.iter().map(|s| csv_cell(s)).collect();
        out.push_str(&cells.join(","));
        out.push_str("\r\n");
    }
    out
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_new_contact_has_no_empty_fields() {
        let v = super::without_empty(serde_json::json!({
            "DisplayName": "Ann", "MobilePhone1": "", "HomePhones": [], "BusinessPhones": ["1"]
        }));
        assert_eq!(v, serde_json::json!({"DisplayName": "Ann", "BusinessPhones": ["1"]}));
    }

    use super::*;
    use crate::actions::tests::block_on;
    use crate::testkit::Routes;

    fn sample() -> Contact {
        Contact {
            id: "c1".into(),
            display_name: "Smit, Jan; jr\\".into(),
            given_name: "Jan".into(),
            surname: "Smit".into(),
            emails: vec!["jan@x.com".into()],
            phones: vec![
                Phone {
                    kind: PhoneKind::Mobile,
                    number: "+32 470 12 34 56".into(),
                },
                Phone {
                    kind: PhoneKind::Business,
                    number: "02 123 45 67".into(),
                },
            ],
            company: "ACME".into(),
            job_title: "Line\nTwo".into(),
            department: "IT".into(),
            categories: vec!["Klant".into()],
            folder_id: String::new(),
        }
    }

    #[test]
    fn contact_is_parsed() {
        let v = json!({
            "Id": "c/1", "DisplayName": "Jan\u{1b} Smit", "GivenName": "Jan", "Surname": "Smit",
            "EmailAddresses": [{"Address": "jan@x.com", "Name": "Jan"}, {"Name": "no address"}],
            "BusinessPhones": ["02 123"], "HomePhones": [], "MobilePhone1": "0470",
            "Phones": [{"Type": "Home", "Number": "09 876"}],
            "CompanyName": "ACME", "Categories": ["A"], "ParentFolderId": "f"
        });
        let c = parse_contact(&v).unwrap();
        assert_eq!(c.display_name, "Jan Smit");
        assert_eq!(c.emails, ["jan@x.com"]);
        // the v2.0 fields and the beta Phones list both count
        assert_eq!(c.phones.len(), 3);
        assert_eq!(c.phones[1].kind, PhoneKind::Mobile);
        assert_eq!(
            (c.phones[2].kind, c.phones[2].number.as_str()),
            (PhoneKind::Home, "09 876")
        );
        assert!(parse_contact(&json!({"DisplayName": "no id"})).is_none());
    }

    #[test]
    fn vcard_round_trip() {
        let card = to_vcard(&sample());
        assert!(card.contains("FN:Smit\\, Jan\\; jr\\\\\r\n"));
        assert!(card.contains("TITLE:Line\\nTwo"));
        assert!(card.contains("TEL;TYPE=CELL:+32 470 12 34 56"));
        assert!(card.split("\r\n").all(|l| l.len() <= 75));
        let back = from_vcard(&card);
        assert_eq!(back.len(), 1);
        let b = &back[0];
        assert_eq!(b.display_name, "Smit, Jan; jr\\");
        assert_eq!((b.given_name.as_str(), b.surname.as_str()), ("Jan", "Smit"));
        assert_eq!(b.emails, ["jan@x.com"]);
        assert_eq!(b.phones, sample().phones);
        assert_eq!((b.company.as_str(), b.department.as_str()), ("ACME", "IT"));
        assert_eq!(b.job_title, "Line Two");
    }

    #[test]
    fn long_lines_fold_and_unfold() {
        let mut c = sample();
        c.display_name = "é".repeat(100);
        let card = to_vcard(&c);
        assert!(card.split("\r\n").all(|l| l.len() <= 75));
        assert_eq!(from_vcard(&card)[0].display_name, c.display_name);
    }

    #[test]
    fn vcard_import_of_odd_files() {
        let text = "BEGIN:VCARD\nVERSION:2.1\nN:Peeters;An\nFN:An\n  Peeters\nitem1.EMAIL;type=INTERNET:an@x.be\nTEL;CELL:0470 11\nTEL;TYPE=\"home\":tel:+3211\nPHOTO;ENCODING=b:AAAA\nX-FOO:bar\nEND:VCARD\r\n\
            BEGIN:VCARD\nEMAIL:bad address\nEND:VCARD\nTEL:1\nBEGIN:VCARD\nFN:Two\nEND:VCARD\n";
        let cards = from_vcard(text);
        assert_eq!(cards.len(), 2);
        let a = &cards[0];
        assert_eq!(a.display_name, "An Peeters");
        assert_eq!(a.surname, "Peeters");
        assert_eq!(a.emails, ["an@x.be"]);
        assert_eq!(a.phones[0].kind, PhoneKind::Mobile);
        assert_eq!(
            a.phones[1],
            Phone {
                kind: PhoneKind::Home,
                number: "+3211".into()
            }
        );
        assert_eq!(cards[1].display_name, "Two");
        assert!(from_vcard("").is_empty());
        assert!(from_vcard(&"x".repeat(MAX_VCARD_BYTES + 1)).is_empty());
    }

    #[test]
    fn csv_quotes_and_blocks_formulas() {
        let mut c = sample();
        c.company = "=HYPERLINK(\"x\")".into();
        let csv = to_csv(&[c]);
        let row = csv.lines().nth(1).unwrap();
        assert!(row.starts_with("\"Smit, Jan; jr\\\",Jan,Smit,jan@x.com,,,"));
        assert!(row.contains(",'+32 470 12 34 56,"));
        assert!(csv.contains("\"'=HYPERLINK(\"\"x\"\")\""));
        // the newline in the job title stays inside the quotes
        assert!(csv.contains("\"Line\nTwo\""));
        assert_eq!(csv_cell("@cmd"), "'@cmd");
        assert_eq!(csv_cell("plain"), "plain");
    }

    #[test]
    fn create_update_delete_requests() {
        let api = Routes::new(vec![
            (
                "/api/beta/me/contactfolders/f%2F1/contacts",
                Ok(json!({"Id": "new"})),
            ),
            ("/api/beta/me/contacts/", Ok(Value::Null)),
        ]);
        let n = NewContact::from(&sample());
        assert_eq!(
            block_on(create_contact(&api, &n, Some("f/1"))).unwrap(),
            "new"
        );
        block_on(update_contact(&api, "c/1", &n)).unwrap();
        block_on(delete_contact(&api, "c/1")).unwrap();
        let calls = api.calls.lock().unwrap();
        let b = calls[0].body.as_ref().unwrap();
        assert_eq!(b["MobilePhone1"], "+32 470 12 34 56");
        assert_eq!(b["BusinessPhones"], json!(["02 123 45 67"]));
        assert_eq!(b["EmailAddresses"][0]["Address"], "jan@x.com");
        assert_eq!(
            (calls[1].method, calls[1].path.as_str()),
            (Method::Patch, "/api/beta/me/contacts/c%2F1")
        );
        assert_eq!(calls[2].method, Method::Delete);
    }

    #[test]
    fn bad_contacts_are_refused() {
        let bad = |f: fn(&mut NewContact)| {
            let mut c = NewContact::from(&sample());
            f(&mut c);
            contact_json(&c).unwrap_err().to_string()
        };
        assert!(bad(|c| c.emails = vec!["nope".into()]).contains("not a valid address"));
        assert!(bad(|c| c.emails = vec!["a@x.com".into(); 4]).contains("at most 3"));
        assert!(bad(|c| c.phones[0].number = "call me".into()).contains("phone"));
        assert!(bad(|c| c.company = "x".repeat(600)).contains("too long"));
        assert!(bad(|c| *c = NewContact::default()).contains("name or a mail"));
        // no display name: made from first and last name
        let mut c = NewContact::from(&sample());
        c.display_name.clear();
        assert_eq!(contact_json(&c).unwrap()["DisplayName"], "Jan Smit");
    }

    #[test]
    fn list_follows_pages() {
        let api = Routes::new(vec![
            (
                "/api/beta/me/contacts?$skip",
                Ok(json!({"value": [{"Id": "b"}]})),
            ),
            (
                "/api/beta/me/contacts?",
                Ok(json!({"value": [{"Id": "a"}, {"no": "id"}],
                "@odata.nextLink": "https://outlook.office.com/api/beta/me/contacts?$skip=500"})),
            ),
            (
                "/api/beta/me/contactfolders?",
                Ok(json!({"value": [{"Id": "f", "DisplayName": "Werk"}]})),
            ),
        ]);
        let list = block_on(contacts(&api, None)).unwrap();
        assert_eq!(
            list.iter().map(|c| c.id.as_str()).collect::<Vec<_>>(),
            ["a", "b"]
        );
        let folders = block_on(contact_folders(&api)).unwrap();
        assert_eq!(folders[0].name, "Werk");
    }

    #[test]
    fn contact_folder_names_are_checked() {
        assert!(folder_name("  ").is_err());
        assert!(folder_name("a\u{7}b").is_err());
        assert!(folder_name(&"x".repeat(MAX_FOLDER_NAME + 1)).is_err());
        assert_eq!(folder_name("  Klanten ").unwrap(), "Klanten");
    }

    #[test]
    fn a_moved_contact_keeps_its_fields_but_not_the_server_ones() {
        let full = json!({
            "@odata.context": "x",
            "@odata.etag": "y",
            "Id": "A1",
            "ChangeKey": "c",
            "ParentFolderId": "F",
            "CreatedDateTime": "2026-01-01T00:00:00Z",
            "LastModifiedDateTime": "2026-01-02T00:00:00Z",
            "GivenName": "Ann",
            "Birthday": "1990-05-01T00:00:00Z",
            "HomeAddress": {"City": "Gent"},
            "PersonalNotes": "met at the fair"
        });
        let copy = copy_of(&full).unwrap();
        let obj = copy.as_object().unwrap();
        assert_eq!(obj.len(), 4);
        assert_eq!(obj["GivenName"], "Ann");
        assert_eq!(obj["HomeAddress"]["City"], "Gent");
        assert!(!obj.contains_key("Id") && !obj.contains_key("@odata.etag"));
        assert!(copy_of(&json!("nope")).is_err());
        assert!(copy_of(&json!({"Id": "x"})).is_err());
    }

    #[test]
    fn photo_types_come_from_the_first_bytes() {
        assert_eq!(image_type(&[0xFF, 0xD8, 0xFF, 0xE0]), Some("image/jpeg"));
        assert_eq!(image_type(b"\x89PNG\r\n"), Some("image/png"));
        assert_eq!(image_type(b"GIF89a"), Some("image/gif"));
        assert_eq!(image_type(b"<html>"), None);
        assert_eq!(image_type(&[]), None);
    }
}
