// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The shape of the contact list: the A-Z groups and the column widths for the room
//! there is. Plain functions, so the tests can check them without a window.

use mail::contacts::Contact;

/// One line of the list: a letter header or a contact (index in the sorted list).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Row {
    Letter(char),
    Contact(usize),
}

/// The text the list sorts on: the first name order uses the whole name, the last name
/// order the surname (the name when there is none).
pub(crate) fn sort_key(c: &Contact, by_last: bool) -> String {
    let base = if by_last && !c.surname.trim().is_empty() {
        &c.surname
    } else if c.display_name.trim().is_empty() {
        c.emails.first().map(String::as_str).unwrap_or("")
    } else {
        &c.display_name
    };
    base.trim().to_lowercase()
}

/// The group letter of a sort key: A-Z with the accents taken off, the rest under #.
pub(crate) fn letter_of(key: &str) -> char {
    let Some(ch) = key.chars().find(|c| c.is_alphanumeric()) else {
        return '#';
    };
    let up = fold(ch).to_ascii_uppercase();
    if up.is_ascii_uppercase() { up } else { '#' }
}

/// the common accented letters to their plain one, enough for names
fn fold(c: char) -> char {
    match c {
        'à' | 'á' | 'â' | 'ã' | 'ä' | 'å' | 'À' | 'Á' | 'Â' | 'Ã' | 'Ä' | 'Å' => 'a',
        'ç' | 'Ç' | 'č' | 'Č' | 'ć' => 'c',
        'è' | 'é' | 'ê' | 'ë' | 'È' | 'É' | 'Ê' | 'Ë' | 'ě' => 'e',
        'ì' | 'í' | 'î' | 'ï' | 'Ì' | 'Í' | 'Î' | 'Ï' | 'İ' => 'i',
        'ñ' | 'Ñ' | 'ń' => 'n',
        'ò' | 'ó' | 'ô' | 'õ' | 'ö' | 'ø' | 'Ò' | 'Ó' | 'Ô' | 'Õ' | 'Ö' | 'Ø' => 'o',
        'ù' | 'ú' | 'û' | 'ü' | 'Ù' | 'Ú' | 'Û' | 'Ü' => 'u',
        'ý' | 'ÿ' | 'Ý' => 'y',
        'š' | 'Š' | 'ś' | 'ß' => 's',
        'ž' | 'Ž' | 'ź' | 'ż' => 'z',
        other => other,
    }
}

/// Sort the contacts and cut them in letter groups. The # group comes last, like
/// outlook. Gives the sorted contacts and the rows with headers.
pub(crate) fn grouped(list: Vec<&Contact>, by_last: bool) -> (Vec<&Contact>, Vec<Row>) {
    let mut keyed: Vec<(char, String, &Contact)> = list
        .into_iter()
        .map(|c| {
            let k = sort_key(c, by_last);
            (letter_of(&k), k, c)
        })
        .collect();
    // # after Z, then the key, the id keeps equal names in a fixed order
    keyed.sort_by(|a, b| {
        (a.0 == '#', a.0, &a.1, &a.2.id).cmp(&(b.0 == '#', b.0, &b.1, &b.2.id))
    });
    let mut rows = Vec::with_capacity(keyed.len() + 27);
    let mut last = None;
    let mut out = Vec::with_capacity(keyed.len());
    for (i, (l, _, c)) in keyed.into_iter().enumerate() {
        if last != Some(l) {
            rows.push(Row::Letter(l));
            last = Some(l);
        }
        rows.push(Row::Contact(i));
        out.push(c);
    }
    (out, rows)
}

/// The next contact for up / down: from the open one `delta` on, the ends hold.
pub(crate) fn step_index(len: usize, open: Option<usize>, delta: isize) -> Option<usize> {
    if len == 0 {
        return None;
    }
    Some(match open {
        Some(i) => i.saturating_add_signed(delta).min(len - 1),
        None if delta < 0 => len - 1,
        None => 0,
    })
}

/// Column widths in px for the table; 0 is a column left out for lack of room.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Cols {
    pub name: f32,
    pub mail: f32,
    pub phone: f32,
    pub company: f32,
    pub title: f32,
}

/// tick, star and picture in front of the name, with their gaps and the side padding
pub(crate) const LEAD_W: f32 = 18. + 18. + 32. + 3. * 12. + 2. * 20.;
/// gap between two columns
pub(crate) const GAP: f32 = 12.;

/// Widths for a table `avail` px wide. Name and mail always; company, phone and job
/// title as room allows, in that order. Spare room grows the columns up to a cap so
/// no column stands far from the next one; the rest stays at the end of the row.
pub(crate) fn columns(avail: f32) -> Cols {
    // (min, max) per column
    const NAME: (f32, f32) = (180., 300.);
    const MAIL: (f32, f32) = (200., 320.);
    const COMPANY: (f32, f32) = (140., 240.);
    const PHONE: (f32, f32) = (130., 170.);
    const TITLE: (f32, f32) = (140., 260.);
    let room = (avail - LEAD_W).max(NAME.0 + MAIL.0 + GAP);
    let mut used = NAME.0 + MAIL.0 + GAP;
    let mut take = |min: f32| {
        if used + GAP + min <= room {
            used += GAP + min;
            true
        } else {
            false
        }
    };
    let company = take(COMPANY.0);
    let phone = take(PHONE.0);
    let title = take(TITLE.0);
    let mut c = Cols {
        name: NAME.0,
        mail: MAIL.0,
        phone: if phone { PHONE.0 } else { 0. },
        company: if company { COMPANY.0 } else { 0. },
        title: if title { TITLE.0 } else { 0. },
    };
    // share the spare room by the growth each column still has
    let spare = room - used;
    let grow = [
        (NAME.1 - NAME.0, true),
        (MAIL.1 - MAIL.0, true),
        (PHONE.1 - PHONE.0, phone),
        (COMPANY.1 - COMPANY.0, company),
        (TITLE.1 - TITLE.0, title),
    ];
    let total: f32 = grow.iter().filter(|g| g.1).map(|g| g.0).sum();
    if spare > 0. && total > 0. {
        let part = (spare / total).min(1.);
        c.name += grow[0].0 * part;
        c.mail += grow[1].0 * part;
        if phone {
            c.phone += grow[2].0 * part;
        }
        if company {
            c.company += grow[3].0 * part;
        }
        if title {
            c.title += grow[4].0 * part;
        }
    }
    c
}

#[cfg(test)]
mod tests {
    use super::*;

    fn c(id: &str, name: &str, surname: &str) -> Contact {
        Contact {
            id: id.into(),
            display_name: name.into(),
            surname: surname.into(),
            ..Contact::default()
        }
    }

    #[test]
    fn letters_fold_accents_and_odd_ones_go_under_hash() {
        assert_eq!(letter_of("émile"), 'E');
        assert_eq!(letter_of("ömer"), 'O');
        assert_eq!(letter_of("  bram"), 'B');
        assert_eq!(letter_of("123 shop"), '#');
        assert_eq!(letter_of(""), '#');
        assert_eq!(letter_of("łukasz"), '#');
    }

    #[test]
    fn groups_have_one_header_per_letter_and_hash_last() {
        let a = c("1", "Bram Aerts", "Aerts");
        let b = c("2", "Aline Smets", "Smets");
        let d = c("3", "Bjorn Claes", "Claes");
        let e = c("4", "42 Studio", "");
        let (sorted, rows) = grouped(vec![&a, &b, &d, &e], false);
        let names: Vec<_> = sorted.iter().map(|c| c.display_name.as_str()).collect();
        assert_eq!(names, ["Aline Smets", "Bjorn Claes", "Bram Aerts", "42 Studio"]);
        assert_eq!(
            rows,
            [
                Row::Letter('A'),
                Row::Contact(0),
                Row::Letter('B'),
                Row::Contact(1),
                Row::Contact(2),
                Row::Letter('#'),
                Row::Contact(3),
            ]
        );
    }

    #[test]
    fn last_name_order_groups_on_the_surname() {
        let a = c("1", "Bram Aerts", "Aerts");
        let b = c("2", "Aline Smets", "Smets");
        let (sorted, rows) = grouped(vec![&b, &a], true);
        assert_eq!(sorted[0].id, "1");
        assert_eq!(rows[0], Row::Letter('A'));
        assert_eq!(rows[2], Row::Letter('S'));
    }

    #[test]
    fn up_and_down_stop_at_the_ends() {
        assert_eq!(step_index(0, None, 1), None);
        assert_eq!(step_index(5, None, 1), Some(0));
        assert_eq!(step_index(5, None, -1), Some(4));
        assert_eq!(step_index(5, Some(4), 1), Some(4));
        assert_eq!(step_index(5, Some(0), -1), Some(0));
        assert_eq!(step_index(5, Some(2), 1), Some(3));
    }

    #[test]
    fn narrow_tables_drop_columns_wide_ones_keep_them_close() {
        let narrow = columns(560.);
        assert!(narrow.name >= 180. && narrow.mail >= 200.);
        assert_eq!((narrow.phone, narrow.title), (0., 0.));
        let wide = columns(1400.);
        assert!(wide.phone > 0. && wide.company > 0. && wide.title > 0.);
        // capped: no column runs off far from the next
        assert!(wide.name <= 300. && wide.mail <= 320.);
        let all = LEAD_W + wide.name + wide.mail + wide.phone + wide.company + wide.title + 4. * GAP;
        assert!(all <= 1400. + 0.5);
    }
}
