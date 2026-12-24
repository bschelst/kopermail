// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! A person as text for the To and Cc fields.

/// `Name <address>`. The name comes from outside and the field is split again later: a
/// name with an address, a `;` or a loose quote in it would add or hide a person.
/// `Last, First` stays as it is
pub fn address_line(name: &str, address: &str) -> String {
    let with_address = name.contains('@');
    let safe: String = name
        .chars()
        .map(|c| match c {
            ';' | '<' | '>' | '"' => ' ',
            ',' if with_address => ' ',
            c if c.is_control() => ' ',
            c => c,
        })
        .collect();
    let name = safe.split_whitespace().collect::<Vec<_>>().join(" ");
    if name.is_empty() { address.to_owned() } else { format!("{name} <{address}>") }
}

#[cfg(test)]
mod tests {
    use super::address_line;

    #[test]
    fn a_name_adds_nobody() {
        assert_eq!(address_line("Vos, Lena", "l@x.com"), "Vos, Lena <l@x.com>");
        assert_eq!(address_line("e@y.com, Bob", "b@x.com"), "e@y.com Bob <b@x.com>");
        assert_eq!(address_line("A; \"B\n<c@y.com>", "b@x.com"), "A B c@y.com <b@x.com>");
        assert_eq!(address_line("\"\"", "b@x.com"), "b@x.com");
    }
}
