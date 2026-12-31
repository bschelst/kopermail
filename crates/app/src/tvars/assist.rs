// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! What the writing help of the signature and template editor gets to know: the
//! variables (from the same list as "Insert variable"), and a check of the answer for
//! variables that do not exist.

use lang::tr;
use settings::TemplateKind;

use super::catalog::{VARS, Var};

/// the variables that make sense in a signature: about me and the date, no mail
const SIGNATURE_VARS: [&str; 14] = [
    "date", "time", "dayofweek", "year", "week", "dateformat", "myname", "myfname", "myaddr",
    "mytitle", "mycompany", "myphone", "accountname", "cookie",
];

/// What the help does with the text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Ask {
    /// new from what the user typed
    Write,
    Improve,
    Shorter,
    Formal,
}

impl Ask {
    pub(crate) const ALL: [Ask; 4] = [Self::Write, Self::Improve, Self::Shorter, Self::Formal];

    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Write => tr!("Write it"),
            Self::Improve => tr!("Improve"),
            Self::Shorter => tr!("Shorter"),
            Self::Formal => tr!("More formal"),
        }
    }

    fn task(self) -> &'static str {
        match self {
            Self::Write => {
                "Write it new, from what the user wants. The current text below is only there \
                 for context and may be empty."
            }
            Self::Improve => {
                "Improve the text below: clear, correct and friendly. Keep the meaning and the \
                 language."
            }
            Self::Shorter => "Make the text below shorter, keep everything that matters. Keep the language.",
            Self::Formal => {
                "Rewrite the text below in a more formal, professional tone. Keep the language."
            }
        }
    }
}

/// The lowercase name of a variable as it is written, "{{KM_DateFormat=..." gives "dateformat".
fn name_of(insert: &str) -> String {
    let rest = insert
        .get(5..)
        .filter(|_| insert.get(..5).is_some_and(|p| p.eq_ignore_ascii_case("{{km_")))
        .unwrap_or("");
    rest.chars()
        .take_while(char::is_ascii_alphanumeric)
        .collect::<String>()
        .to_ascii_lowercase()
}

/// The variables for a template (`kind` Some) or a signature (None).
pub(crate) fn allowed(kind: Option<TemplateKind>) -> Vec<&'static Var> {
    VARS.iter()
        .filter(|v| kind.is_some() || SIGNATURE_VARS.contains(&name_of(v.insert).as_str()))
        .collect()
}

/// One line per variable with its meaning, for the prompt.
pub(crate) fn var_list(kind: Option<TemplateKind>) -> String {
    allowed(kind)
        .iter()
        .map(|v| format!("{}: {}", v.insert, v.meaning))
        .collect::<Vec<_>>()
        .join("\n")
}

/// a few examples of where a variable fits, only ones from the list
fn hints(kind: Option<TemplateKind>) -> &'static str {
    match kind {
        None => {
            "For example {{KM_MyName}} for the user's name, {{KM_MyTitle}}, {{KM_MyCompany}} and \
             {{KM_MyPhone}} in place of a typed name, title, company or phone."
        }
        Some(TemplateKind::New) => {
            "For example {{KM_ToFName}} for the first name of the person the mail goes to, \
             {{KM_MyFName}} for the user's own first name, {{KM_Greeting}} for good morning or \
             afternoon, {{KM_Cursor}} where the typing starts and {{KM_Signature}} for the \
             signature."
        }
        Some(_) => {
            "For example {{KM_ToFName}} for the first name of the person the mail goes to (the \
             one who wrote the original), {{KM_MyFName}} for the user's own first name, \
             {{KM_Cursor}} where the typing starts, {{KM_Signature}} for the signature and \
             {{KM_Quotes}} for the original mail as a quote."
        }
    }
}

/// The whole question: the task, the wish of the user, the rules, the variables, then
/// the html after a line. `part`: only a selected part goes out.
pub(crate) fn prompt(ask: Ask, wish: &str, kind: Option<TemplateKind>, part: bool, html: &str) -> String {
    let what = match kind {
        None => "an email signature",
        Some(TemplateKind::New) => "an email template for new mails",
        Some(TemplateKind::Reply) => "an email template for replies",
        Some(TemplateKind::Forward) => "an email template for forwards",
    };
    let used = if kind.is_some() { "template" } else { "signature" };
    let mut out = format!("You help to write {what} in a mail program.\n{}\n", ask.task());
    let wish = wish.trim();
    if !wish.is_empty() {
        out.push_str(&format!("What the user wants: {wish}\n"));
    }
    if part {
        out.push_str(&format!(
            "The text below is a selected part of the {used}, answer with that part only.\n"
        ));
    }
    out.push_str(
        "The text is HTML. Use only p, br, h1 to h3, b, i, u, s, ul, ol, li, table, tr, td, \
         blockquote and a. No styles, no scripts, no images.\n\
         Each picture is a token like [[picture 1: ...]]. Keep every token exactly once.\n",
    );
    out.push_str(&format!(
        "Variables: a text like {{{{KM_Name}}}} is filled in when the {used} is used. These are \
         the only variables there are, each with its meaning:\n{}\n",
        var_list(kind)
    ));
    out.push_str(&format!(
        "Use them where they fit. {} Keep the variables that are in the text already. Never \
         write a {{{{KM_...}}}} variable that is not in this list.\n",
        hints(kind)
    ));
    out.push_str("Answer with the HTML only: no explanation, no markdown.\n\n---\n");
    out.push_str(html);
    out
}

/// Every {{KM_x}} in `text` that is not in the list, once each, as it was written.
pub(crate) fn unknown_vars(text: &str, kind: Option<TemplateKind>) -> Vec<String> {
    let known: Vec<String> = allowed(kind)
        .iter()
        .map(|v| name_of(v.insert))
        // the If example has more names in it, "if" itself is known too
        .chain(kind.is_some().then(|| "if".to_owned()))
        .collect();
    let mut out: Vec<String> = Vec::new();
    let mut from = 0;
    while let Some(i) = text.get(from..).and_then(|t| t.find("{{")) {
        let at = from + i;
        from = at + 2;
        // not ascii right after the braces: no variable, get gives None then
        if !text.get(at..at + 5).is_some_and(|h| h.eq_ignore_ascii_case("{{km_")) {
            continue;
        }
        let name: String = text
            .get(at + 5..)
            .unwrap_or("")
            .chars()
            .take_while(char::is_ascii_alphanumeric)
            .collect();
        if name.is_empty() || known.contains(&name.to_ascii_lowercase()) {
            continue;
        }
        let shown = format!("{{{{KM_{name}}}}}");
        if !out.contains(&shown) {
            out.push(shown);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_variable_list_goes_in_the_prompt() {
        let p = prompt(Ask::Write, "thank them, back by Friday", Some(TemplateKind::Reply), false, "<p>x</p>");
        for v in &VARS {
            assert!(p.contains(&format!("{}: {}", v.insert, v.meaning)), "{} missing", v.insert);
        }
        assert!(p.contains("thank them, back by Friday"));
        assert!(p.contains("template for replies"));
        assert!(p.ends_with("---\n<p>x</p>"));
        assert!(p.contains("Never write"));
        assert!(!p.contains("selected part"));
        let part = prompt(Ask::Shorter, "", None, true, "<p>y</p>");
        assert!(part.contains("selected part of the signature"));
        assert!(!part.contains("What the user wants"));
    }

    #[test]
    fn a_signature_gets_only_its_own_variables() {
        let sig = allowed(None);
        let names: Vec<String> = sig.iter().map(|v| name_of(v.insert)).collect();
        assert_eq!(names.len(), SIGNATURE_VARS.len());
        for n in ["myname", "mytitle", "myphone", "date", "cookie"] {
            assert!(names.iter().any(|x| x == n), "{n}");
        }
        for n in ["quotes", "tofname", "cursor", "signature", "ofromname", "clipboard"] {
            assert!(!names.iter().any(|x| x == n), "{n}");
        }
        let p = prompt(Ask::Improve, "", None, false, "");
        assert!(!p.contains("{{KM_Quotes}}"));
        assert!(p.contains("{{KM_MyPhone}}: "));
        assert_eq!(allowed(Some(TemplateKind::New)).len(), VARS.len());
    }

    #[test]
    fn the_hints_name_only_listed_variables() {
        for kind in [None, Some(TemplateKind::New), Some(TemplateKind::Reply), Some(TemplateKind::Forward)] {
            assert!(unknown_vars(hints(kind), kind).is_empty(), "{kind:?}");
        }
    }

    #[test]
    fn unknown_variables_are_found() {
        let t = "Hi {{KM_FName}}, {{km_tofname}} {{KM_Date}} {{KM_FName}} {{KM_If:\"{{KM_ToFName}}\":\"a\":\"b\"}} {{x}} {{KM_}} {{KM_Nope=\"a\"}}";
        assert_eq!(unknown_vars(t, Some(TemplateKind::Reply)), vec!["{{KM_FName}}", "{{KM_Nope}}"]);
        // in a signature the mail ones are unknown
        let s = unknown_vars("{{KM_MyName}} {{KM_Quotes}}", None);
        assert_eq!(s, vec!["{{KM_Quotes}}"]);
        assert!(unknown_vars("", None).is_empty());
        // cut off at the end, and not ascii: no panic
        assert!(unknown_vars("é{{K", None).is_empty());
        assert!(unknown_vars("{{KM_ä}}", None).is_empty());
    }
}
