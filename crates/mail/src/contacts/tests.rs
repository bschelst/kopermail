// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

#[test]
fn a_new_contact_has_no_empty_fields() {
    let v = super::without_empty(serde_json::json!({
        "DisplayName": "Ann", "MobilePhone1": "", "HomePhones": [], "BusinessPhones": ["1"]
    }));
    assert_eq!(v, serde_json::json!({"DisplayName": "Ann", "BusinessPhones": ["1"]}));
}

use super::*;
use super::folders::folder_name;
use super::csv::csv_cell;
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

#[test]
fn a_contact_without_display_name_still_has_a_name() {
    let name = |v: Value| parse_contact(&v).unwrap().display_name;
    assert_eq!(name(json!({"Id": "1", "DisplayName": "Ann", "FileAs": "x"})), "Ann");
    assert_eq!(name(json!({"Id": "1", "DisplayName": " ", "GivenName": "Ann", "Surname": "Peeters"})), "Ann Peeters");
    assert_eq!(name(json!({"Id": "1", "DisplayName": null, "FileAs": "Peeters, Ann"})), "Peeters, Ann");
    let mail = json!({"Id": "1", "EmailAddresses": [{"Name": "", "Address": null}, {"Name": "Ann P", "Address": "a@x.com"}]});
    assert_eq!(name(mail), "Ann P");
    assert_eq!(name(json!({"Id": "1", "CompanyName": "X"})), "");
}
