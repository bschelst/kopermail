// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The To, Cc and Bcc lines as lists of people, like outlook shows them: one token per
//! person. What goes in the draft is still parsed by `split_addresses`, so a list
//! gives the same addresses as the old one line of text did.

use mail::{bare_address, split_addresses};

use super::AddressField;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Recipients {
    pub to: Vec<String>,
    pub cc: Vec<String>,
    pub bcc: Vec<String>,
}

/// The keys out of `put` that are in no field any more, the user took those people off.
pub(super) fn taken_off(put: &[String], now: &Recipients) -> Vec<String> {
    let here: Vec<String> = now.to.iter().chain(&now.cc).chain(&now.bcc).map(|r| key_of(r)).collect();
    put.iter().filter(|k| !here.contains(k)).cloned().collect()
}

/// Was `sender`, who the reply answers to, in the fields and did the user take him off?
pub(super) fn sender_off(sender: Option<&String>, put: &[String], now: &Recipients) -> bool {
    sender.is_some_and(|k| taken_off(put, now).contains(k))
}

/// What a mention did to the recipients.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Mentioned {
    /// was in To already, nothing changed
    Already,
    /// added to To
    Added,
    /// was in Cc or Bcc, now in To
    Moved,
}

/// Compare key: the bare address in lower case, the text itself when there is none.
pub(crate) fn key_of(entry: &str) -> String {
    bare_address(entry)
        .unwrap_or_else(|| entry.trim())
        .to_ascii_lowercase()
}

/// A real address in it: drawn as a token, else as red text.
pub(crate) fn is_valid(entry: &str) -> bool {
    bare_address(entry).is_some()
}

/// The name on the token: the display name, the address when there is no name.
pub(crate) fn shown_name(entry: &str) -> String {
    let t = entry.trim();
    if t.ends_with('>')
        && let Some(i) = t.rfind('<')
    {
        let name = t.get(..i).unwrap_or("").trim().trim_matches('"').trim();
        if !name.is_empty() {
            return name.to_owned();
        }
        return t.get(i + 1..t.len() - 1).unwrap_or(t).trim().to_owned();
    }
    t.trim_matches('"').to_owned()
}

/// A name for a bare address, from the senders in the caches of all accounts: a reply
/// all showed "luc@x.com" while luc mailed us by name on a other account.
pub(crate) fn known_name(
    stores: &[std::sync::Arc<std::sync::Mutex<store::Store>>],
    address: &str,
) -> Option<String> {
    let addr = address.trim();
    if addr.is_empty() || !addr.contains('@') {
        return None;
    }
    stores
        .iter()
        .filter_map(|st| st.lock().ok().and_then(|s| s.suggest_addresses(addr, 5).ok()))
        .flatten()
        .find_map(|entry| {
            let bare = bare_address(&entry)?;
            let name = shown_name(&entry);
            (bare.eq_ignore_ascii_case(addr) && !name.eq_ignore_ascii_case(addr)).then_some(name)
        })
}

/// The entries with a name where only the address was, when we know one.
pub(crate) fn with_names(
    list: &[String],
    stores: &[std::sync::Arc<std::sync::Mutex<store::Store>>],
) -> Vec<String> {
    list.iter()
        .map(|e| {
            if e.contains('<') {
                return e.clone();
            }
            match known_name(stores, e) {
                Some(n) => named_entry(&n, e.trim()),
                None => e.clone(),
            }
        })
        .collect()
}

/// "Name <addr>", the name quoted when it has a , or ; (else it splits in two)
fn named_entry(name: &str, addr: &str) -> String {
    let clean: String = name.chars().filter(|c| !matches!(c, '<' | '>' | '"') && !c.is_control()).collect();
    if clean.contains([',', ';']) {
        format!("\"{clean}\" <{addr}>")
    } else {
        format!("{clean} <{addr}>")
    }
}

/// The address for the tooltip and "Copy address", the text when it has none.
pub(crate) fn address_of(entry: &str) -> String {
    bare_address(entry).unwrap_or_else(|| entry.trim()).to_owned()
}

/// Typed text split in the finished part (before the last ; or , after an address, or
/// a new line) and the rest that is still being typed. Same rules as
/// `split_addresses`: "Last, First" keeps its comma.
pub(crate) fn split_finished(text: &str) -> (&str, &str) {
    let (mut quoted, mut angle) = (false, false);
    let mut seg_has_at = false;
    let mut cut = None;
    for (i, c) in text.char_indices() {
        match c {
            '"' if !angle => quoted = !quoted,
            '<' if !quoted => angle = true,
            '>' if !quoted => angle = false,
            '@' => seg_has_at = true,
            ';' | '\n' | '\r' if !quoted && !angle => {
                cut = Some(i);
                seg_has_at = false;
            }
            ',' if !quoted && !angle && seg_has_at => {
                cut = Some(i);
                seg_has_at = false;
            }
            _ => {}
        }
    }
    match cut {
        // the separator is one byte, the rest starts right after it
        Some(i) => (&text[..i], text.get(i + 1..).unwrap_or("")),
        None => ("", text),
    }
}

impl Recipients {
    pub fn from_lists(to: &[String], cc: &[String], bcc: &[String]) -> Self {
        Self {
            to: to.to_vec(),
            cc: cc.to_vec(),
            bcc: bcc.to_vec(),
        }
    }

    pub fn list(&self, f: AddressField) -> &[String] {
        match f {
            AddressField::To => &self.to,
            AddressField::Cc => &self.cc,
            AddressField::Bcc => &self.bcc,
        }
    }

    fn list_mut(&mut self, f: AddressField) -> &mut Vec<String> {
        match f {
            AddressField::To => &mut self.to,
            AddressField::Cc => &mut self.cc,
            AddressField::Bcc => &mut self.bcc,
        }
    }

    /// One person at the end of a line, not when that line has them already.
    pub fn add(&mut self, f: AddressField, entry: &str) -> bool {
        let e = entry.trim();
        if e.is_empty() {
            return false;
        }
        let key = key_of(e);
        let list = self.list_mut(f);
        if list.iter().any(|x| key_of(x) == key) {
            return false;
        }
        list.push(e.to_owned());
        true
    }

    /// Typed or pasted text, split like before. Gives how many came in.
    pub fn add_text(&mut self, f: AddressField, text: &str) -> usize {
        // a pasted column of addresses: every line is one
        split_addresses(&text.replace(['\n', '\r'], ";"))
            .iter()
            .filter(|e| self.add(f, e))
            .count()
    }

    pub fn remove(&mut self, f: AddressField, i: usize) -> Option<String> {
        let list = self.list_mut(f);
        (i < list.len()).then(|| list.remove(i))
    }

    /// Off every line, then at the end of `to`: a person is on one line only.
    fn place(&mut self, to: AddressField, entry: String) {
        let key = key_of(&entry);
        for f in [AddressField::To, AddressField::Cc, AddressField::Bcc] {
            self.list_mut(f).retain(|x| key_of(x) != key);
        }
        self.list_mut(to).push(entry);
    }

    /// "Move to" in the menu of a token, or a token dropped on another line.
    pub fn move_to(&mut self, from: AddressField, i: usize, to: AddressField) -> bool {
        if from == to {
            return false;
        }
        let Some(e) = self.remove(from, i) else {
            return false;
        };
        self.place(to, e);
        true
    }

    /// An @mention: the person goes to To, out of Cc and Bcc. Already in To: nothing.
    pub fn mention(&mut self, entry: &str) -> Mentioned {
        let key = key_of(entry);
        if self.to.iter().any(|x| key_of(x) == key) {
            return Mentioned::Already;
        }
        let had = self
            .cc
            .iter()
            .chain(&self.bcc)
            .find(|x| key_of(x) == key)
            .cloned();
        match had {
            Some(e) => {
                self.place(AddressField::To, e);
                Mentioned::Moved
            }
            None => {
                self.place(AddressField::To, entry.trim().to_owned());
                Mentioned::Added
            }
        }
    }

    /// The line as text with what is still typed after it, for `split_addresses`.
    pub fn text_of(&self, f: AddressField, pending: &str) -> String {
        let mut parts: Vec<&str> = self.list(f).iter().map(String::as_str).collect();
        if !pending.trim().is_empty() {
            parts.push(pending);
        }
        parts.join("; ")
    }

    /// Everybody on the three lines, To first.
    pub fn all(&self) -> impl Iterator<Item = &String> {
        self.to.iter().chain(&self.cc).chain(&self.bcc)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use AddressField::{Bcc, Cc, To};

    fn r(to: &[&str], cc: &[&str], bcc: &[&str]) -> Recipients {
        let v = |l: &[&str]| l.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        Recipients::from_lists(&v(to), &v(cc), &v(bcc))
    }

    #[test]
    fn who_was_taken_off_is_known() {
        let put = ["anna@x.com", "bob@x.com"].map(str::to_owned);
        assert!(taken_off(&put, &r(&["Anna <Anna@x.com>"], &["bob@x.com"], &[])).is_empty());
        // moved to bcc is not gone
        assert!(taken_off(&put, &r(&["anna@x.com"], &[], &["bob@x.com"])).is_empty());
        assert_eq!(taken_off(&put, &r(&["anna@x.com", "c@x.com"], &[], &[])), ["bob@x.com"]);
        assert!(taken_off(&[], &r(&[], &[], &[])).is_empty());
        let anna = Some(&put[0]);
        assert!(sender_off(anna, &put, &r(&["bob@x.com"], &[], &[])));
        // an other one is gone, or the sender went to bcc
        assert!(!sender_off(anna, &put, &r(&["anna@x.com"], &[], &[])));
        assert!(!sender_off(anna, &put, &r(&[], &[], &["anna@x.com"])));
        // he was never in it, or not known
        assert!(!sender_off(anna, &put[1..], &r(&[], &[], &[])));
        assert!(!sender_off(None, &put, &r(&[], &[], &[])));
    }

    #[test]
    fn a_known_name_goes_on_a_bare_address() {
        assert_eq!(named_entry("Luc Gelders", "luc@x.com"), "Luc Gelders <luc@x.com>");
        assert_eq!(named_entry("Doe, John", "j@x.com"), "\"Doe, John\" <j@x.com>");
        assert_eq!(shown_name(&named_entry("Doe, John", "j@x.com")), "Doe, John");
    }

    #[test]
    fn names_and_addresses_on_tokens() {
        assert_eq!(shown_name("Ann Lee <ann@x.com>"), "Ann Lee");
        assert_eq!(shown_name("\"Doe, John\" <j@x.com>"), "Doe, John");
        assert_eq!(shown_name("<j@x.com>"), "j@x.com");
        assert_eq!(shown_name("j@x.com"), "j@x.com");
        assert_eq!(address_of("Ann <ann@x.com>"), "ann@x.com");
        assert!(is_valid("Ann <ann@x.com>"));
        assert!(!is_valid("bob"));
    }

    #[test]
    fn finished_part_of_typing() {
        assert_eq!(split_finished("ann@x.com; bo"), ("ann@x.com", " bo"));
        assert_eq!(split_finished("bo"), ("", "bo"));
        // the comma of "Last, First" is part of the name
        assert_eq!(split_finished("Doe, John"), ("", "Doe, John"));
        assert_eq!(split_finished("a@x.com, b"), ("a@x.com", " b"));
        assert_eq!(split_finished("a@x.com\nb@x.com\n"), ("a@x.com\nb@x.com", ""));
        assert_eq!(split_finished("\"A; B\" <a@x.com>"), ("", "\"A; B\" <a@x.com>"));
    }

    #[test]
    fn paste_splits_and_dedupes() {
        let mut l = Recipients::default();
        let n = l.add_text(To, "Doe, John <j@x.com>; ann@x.com, ANN@x.com; bob");
        assert_eq!(n, 3);
        assert_eq!(l.to, vec!["Doe, John <j@x.com>", "ann@x.com", "bob"]);
        assert!(!l.add(To, "Ann <ann@X.com>"));
        assert_eq!(l.add_text(Cc, "c@x.com\r\nd@x.com\n"), 2);
    }

    #[test]
    fn text_gives_the_same_lists_as_before() {
        let typed = "Doe, John <j@x.com>; ann@x.com; \"A; B\" <ab@x.com>";
        let mut l = Recipients::default();
        l.add_text(Cc, typed);
        assert_eq!(split_addresses(&l.text_of(Cc, "")), split_addresses(typed));
        let with = l.text_of(Cc, "z@x.com");
        assert_eq!(split_addresses(&with).last().map(String::as_str), Some("z@x.com"));
        assert_eq!(l.text_of(To, "  "), "");
    }

    #[test]
    fn remove_out_of_range_is_none() {
        let mut l = r(&["a@x.com"], &[], &[]);
        assert_eq!(l.remove(To, 3), None);
        assert_eq!(l.remove(To, 0).as_deref(), Some("a@x.com"));
        assert!(l.to.is_empty());
    }

    #[test]
    fn move_to_takes_them_off_the_other_lines() {
        let mut l = r(&["a@x.com"], &["B <b@x.com>"], &["b@x.com"]);
        assert!(l.move_to(Cc, 0, To));
        assert_eq!(l.to, vec!["a@x.com", "B <b@x.com>"]);
        assert!(l.cc.is_empty() && l.bcc.is_empty());
        assert!(!l.move_to(To, 0, To));
        assert!(!l.move_to(Cc, 5, To));
        assert!(l.move_to(To, 0, Bcc));
        assert_eq!(l.bcc, vec!["a@x.com"]);
    }

    #[test]
    fn mention_moves_to_to() {
        let mut l = r(&["a@x.com"], &["B <b@x.com>"], &["c@x.com"]);
        assert_eq!(l.mention("A <a@x.com>"), Mentioned::Already);
        assert_eq!(l.mention("Bee <b@x.com>"), Mentioned::Moved);
        // the entry as it was in Cc comes along
        assert_eq!(l.to, vec!["a@x.com", "B <b@x.com>"]);
        assert!(l.cc.is_empty());
        assert_eq!(l.mention("c@x.com"), Mentioned::Moved);
        assert!(l.bcc.is_empty());
        assert_eq!(l.mention("D <d@x.com>"), Mentioned::Added);
        assert_eq!(l.to.len(), 4);
    }
}
