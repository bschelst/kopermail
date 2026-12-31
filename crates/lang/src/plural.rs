// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Which form a number takes: "1 mail" and "2 mails", in polish there are more. Only whole
//! numbers, the rules are the ones of unicode (CLDR), the names too.

/// "one", "few", "many"... A language that is not in the list counts like english.
pub(crate) fn suffix(code: &str, n: usize) -> &'static str {
    let (d, h) = (n % 10, n % 100);
    let teen = (11..=14).contains(&h);
    match code.split('-').next().unwrap_or(code) {
        "ja" | "ko" | "zh" | "vi" | "th" | "id" | "ms" => "other",
        // 0 is one thing there too
        "fr" | "hy" => pick(&[(n < 2, "one")]),
        "pt" if code != "pt-PT" => pick(&[(n < 2, "one")]),
        "pl" => pick(&[(n == 1, "one"), ((2..=4).contains(&d) && !teen, "few"), (true, "many")]),
        "ru" | "uk" | "be" => pick(&[
            (d == 1 && h != 11, "one"),
            ((2..=4).contains(&d) && !teen, "few"),
            (true, "many"),
        ]),
        "sr" | "hr" | "bs" => pick(&[(d == 1 && h != 11, "one"), ((2..=4).contains(&d) && !teen, "few")]),
        "cs" | "sk" => pick(&[(n == 1, "one"), ((2..=4).contains(&n), "few")]),
        "sl" => pick(&[(h == 1, "one"), (h == 2, "two"), (h == 3 || h == 4, "few")]),
        "lt" => pick(&[(d == 1 && !(11..=19).contains(&h), "one"), (d >= 2 && !(11..=19).contains(&h), "few")]),
        "ro" => pick(&[(n == 1, "one"), (n == 0 || (1..=19).contains(&h), "few")]),
        "ar" => pick(&[
            (n == 0, "zero"),
            (n == 1, "one"),
            (n == 2, "two"),
            ((3..=10).contains(&h), "few"),
            (h >= 11, "many"),
        ]),
        "he" => pick(&[(n == 1, "one"), (n == 2, "two")]),
        _ => pick(&[(n == 1, "one")]),
    }
}

fn pick(rules: &[(bool, &'static str)]) -> &'static str {
    rules.iter().find(|(yes, _)| *yes).map_or("other", |(_, s)| s)
}

#[cfg(test)]
mod tests {
    use super::suffix;

    #[test]
    fn follows_the_rules_of_each_language() {
        let of = |c: &str, list: &[usize]| list.iter().map(|&n| suffix(c, n)).collect::<Vec<_>>().join(" ");
        assert_eq!(of("nl", &[0, 1, 2, 21]), "other one other other");
        assert_eq!(of("fr", &[0, 1, 2]), "one one other");
        assert_eq!(of("pt-BR", &[0, 2]), "one other");
        assert_eq!(of("pt-PT", &[0, 1]), "other one");
        assert_eq!(of("pl", &[0, 1, 2, 5, 12, 21, 22, 112]), "many one few many many many few many");
        assert_eq!(of("ru", &[1, 2, 5, 11, 21, 111]), "one few many many one many");
        assert_eq!(of("cs", &[1, 3, 5, 22]), "one few other other");
        assert_eq!(of("sl", &[1, 2, 3, 5, 101]), "one two few other one");
        assert_eq!(of("lt", &[1, 2, 10, 11, 21]), "one few other other one");
        assert_eq!(of("ro", &[0, 1, 19, 20, 101]), "few one few other few");
        assert_eq!(of("ar", &[0, 1, 2, 3, 11, 100]), "zero one two few many other");
        assert_eq!(of("ja", &[1, 2]), "other other");
    }
}
