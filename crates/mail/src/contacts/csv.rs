// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Contacts as a csv file.

use super::*;

/// A cell that a spreadsheet would run as formula gets a ' in front.
pub(super) fn csv_cell(s: &str) -> String {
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
