// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! A made-up address book for the demo: 300 people to check scroll, search and the
//! A-Z groups with. All names are invented, all addresses on example.com.

use mail::contacts::{Contact, Phone, PhoneKind};

const FIRST: &[&str] = &[
    "Aline", "Bram", "Céline", "Dries", "Elif", "Floor", "Gust", "Hanne", "Ilias", "Jasper",
    "Kato", "Lander", "Mona", "Nand", "Oona", "Pim", "Quinten", "Roos", "Seppe", "Tine",
    "Ugo", "Vera", "Wout", "Xander", "Yana", "Zeno", "Ömer", "Amira", "Bjorn", "Coralie",
];
const LAST: &[&str] = &[
    "Aerts", "Bosmans", "Claes", "Dierckx", "Engels", "Fonteyn", "Goossens", "Hermans",
    "Isebaert", "Jacobs", "Kerkhofs", "Lemmens", "Mertens", "Nuyts", "Olbrechts", "Peeters",
    "Quintelier", "Renders", "Smets", "Thijs", "Uyttendaele", "Verbeke", "Wouters",
    "Ysebaert", "Zegers", "Van den Broeck-Achterberg",
];
const COMPANY: &[&str] = &[
    "Harbour Freight Example", "Northwind Test Labs", "Atelier Example", "Example Logistics",
    "Blue Dune Studio", "", "Fictional Foods", "Sample & Partners",
];
const TITLE: &[&str] = &[
    "Planner", "Account manager", "Customs officer", "", "Designer", "Team lead",
    "Senior warehouse coordinator for the night shift", "Buyer",
];
const DEPT: &[&str] = &["Logistics", "Finance", "", "Sales", "Customs Desk", "Design"];

/// `n` made-up contacts, sorted on first name like the real list comes in.
pub(crate) fn contacts(n: usize) -> Vec<Contact> {
    let list = (0..n).map(one).collect();
    super::sorted(list)
}

fn one(i: usize) -> Contact {
    let first = FIRST[i % FIRST.len()];
    let last = LAST[(i * 7 + i / FIRST.len()) % LAST.len()];
    let slug = |s: &str| {
        // the accents off, "Ömer" is omer@ and not mer@
        s.to_lowercase()
            .replace('ö', "o")
            .replace('é', "e")
            .chars()
            .filter(|c| c.is_ascii_alphanumeric())
            .collect::<String>()
    };
    let mail = format!("{}.{}{i}@example.com", slug(first), slug(last));
    let mut phones = vec![Phone {
        kind: PhoneKind::Mobile,
        number: format!("+32 470 {:02} {:02} {:02}", i % 97, (i * 3) % 89, (i * 7) % 83),
    }];
    if i.is_multiple_of(3) {
        phones.push(Phone {
            kind: PhoneKind::Business,
            number: format!("+32 3 555 {:02} {:02}", i % 89, (i * 5) % 97),
        });
    }
    Contact {
        id: format!("demo-contact-{i}"),
        display_name: format!("{first} {last}"),
        given_name: first.into(),
        surname: last.into(),
        // a few have a second address, like a private one
        emails: if i.is_multiple_of(11) {
            vec![mail, format!("{}{i}@home.example.com", slug(first))]
        } else {
            vec![mail]
        },
        phones,
        company: COMPANY[i % COMPANY.len()].into(),
        job_title: TITLE[i % TITLE.len()].into(),
        department: DEPT[i % DEPT.len()].into(),
        categories: if i.is_multiple_of(17) { vec!["Suppliers".into()] } else { Vec::new() },
        folder_id: String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn three_hundred_made_up_ones_on_example_com() {
        let list = contacts(300);
        assert_eq!(list.len(), 300);
        assert!(list.iter().all(|c| c.emails[0].ends_with("@example.com")));
        let ids: std::collections::HashSet<_> = list.iter().map(|c| &c.id).collect();
        assert_eq!(ids.len(), 300);
    }
}
