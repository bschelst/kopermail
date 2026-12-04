// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Every variable with its group and a short meaning, for the "Insert variable" list
//! and the autocomplete.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Var {
    pub group: &'static str,
    /// what goes in the text
    pub insert: &'static str,
    pub meaning: &'static str,
}

const fn v(group: &'static str, insert: &'static str, meaning: &'static str) -> Var {
    Var {
        group,
        insert,
        meaning,
    }
}

const DATE: &str = "Date and time";
const ORIG: &str = "Original sender";
const TO: &str = "Recipients";
const ME: &str = "Me";
const BOOK: &str = "Address book";
const MAIL: &str = "Mail";
const INSERT: &str = "Insert";
const OTHER: &str = "Other";

/// the example of a signature by name, the list puts the real names in its place
pub(crate) const SIG_BY_NAME: &str = "{{KM_Signature:\"Name\"}}";

pub(crate) const VARS: [Var; 48] = [
    v(DATE, "{{KM_Date}}", "Today, as in the regional settings"),
    v(DATE, "{{KM_Time}}", "The time now"),
    v(DATE, "{{KM_DayOfWeek}}", "The day of the week"),
    v(DATE, "{{KM_Year}}", "The year"),
    v(DATE, "{{KM_Week}}", "The week number (ISO)"),
    v(DATE, "{{KM_DateFormat=\"dd-MM-yyyy\"}}", "Today in an own pattern"),
    v(DATE, "{{KM_ODate}}", "The date of the original mail"),
    v(DATE, "{{KM_OTime}}", "The time of the original mail"),
    v(ORIG, "{{KM_OFromName}}", "Name of the sender"),
    v(ORIG, "{{KM_OFromFName}}", "First name of the sender"),
    v(ORIG, "{{KM_OFromLName}}", "Last name of the sender"),
    v(ORIG, "{{KM_OFromAddr}}", "Address of the sender"),
    v(ORIG, "{{KM_OFromDomain}}", "Domain of the sender"),
    v(TO, "{{KM_ToName}}", "Name of the first recipient"),
    v(TO, "{{KM_ToFName}}", "First name of the first recipient"),
    v(TO, "{{KM_ToLName}}", "Last name of the first recipient"),
    v(TO, "{{KM_ToAddr}}", "Address of the first recipient"),
    v(TO, "{{KM_ToList}}", "All recipients"),
    v(TO, "{{KM_CCList}}", "All Cc recipients"),
    v(ME, "{{KM_MyName}}", "Your name"),
    v(ME, "{{KM_MyFName}}", "Your first name"),
    v(ME, "{{KM_MyAddr}}", "Your address"),
    v(ME, "{{KM_MyTitle}}", "Your job title"),
    v(ME, "{{KM_MyCompany}}", "Your company"),
    v(ME, "{{KM_MyPhone}}", "Your phone"),
    v(BOOK, "{{KM_ABToFName}}", "First name of the recipient, from People"),
    v(BOOK, "{{KM_ABToLName}}", "Last name of the recipient, from People"),
    v(BOOK, "{{KM_ABOFromFName}}", "First name of the sender, from People"),
    v(BOOK, "{{KM_ABOFromLName}}", "Last name of the sender, from People"),
    v(MAIL, "{{KM_Subj}}", "Subject without RE: and FW:"),
    v(MAIL, "{{KM_OSubject}}", "Subject of the original mail"),
    v(MAIL, "{{KM_Quotes}}", "The original mail as a quote"),
    v(MAIL, "{{KM_Quotes=\"text\"}}", "This text as a quote"),
    v(MAIL, "{{KM_Text}}", "The original text, without quote marks"),
    v(MAIL, "{{KM_AttachNames}}", "Names of the attachments"),
    v(MAIL, "{{KM_MsgSize}}", "Size of the original mail"),
    v(INSERT, "{{KM_Cursor}}", "The cursor goes here"),
    v(INSERT, "{{KM_Clipboard}}", "What is on the clipboard"),
    v(INSERT, "{{KM_Signature}}", "Your signature"),
    v(INSERT, SIG_BY_NAME, "The signature with this name"),
    v(INSERT, "{{KM_Template=\"name\"}}", "Another template"),
    v(OTHER, "{{KM_AccountName}}", "Name of the account"),
    v(OTHER, "{{KM_Priority=\"High\"}}", "Importance: High, Normal or Low"),
    v(OTHER, "{{KM_Blank}}", "An empty line"),
    v(OTHER, "{{KM_Clear}}", "Clears the template text before it"),
    v(OTHER, "{{KM_Greeting}}", "Good morning, afternoon or evening"),
    v(OTHER, "{{KM_Cookie}}", "A random line of your quotes"),
    v(
        OTHER,
        "{{KM_If:\"{{KM_ToFName}}\":\"Hello {{KM_ToFName}},\":\"Hello,\"}}",
        "The second part when the first is not empty, else the third",
    ),
];

/// The variables that match a search, case does not matter. "{{km_to" and "{{to"
/// work like "to". A hit in the name wins: only when no name has it the meanings
/// count, so "to" gives the To ones and not "Today".
pub(crate) fn find(query: &str) -> Vec<&'static Var> {
    let q = query.trim().to_ascii_lowercase();
    let q = q.strip_prefix("{{").unwrap_or(&q);
    let q = q.strip_prefix("km_").unwrap_or(q);
    if q.is_empty() {
        return VARS.iter().collect();
    }
    let by_name: Vec<&'static Var> = VARS
        .iter()
        .filter(|v| v.insert.to_ascii_lowercase()[5..].contains(q))
        .collect();
    if !by_name.is_empty() {
        return by_name;
    }
    VARS.iter()
        .filter(|v| v.meaning.to_ascii_lowercase().contains(q))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_variable_is_known_to_the_engine() {
        let ctx = super::super::Ctx::default();
        for v in &VARS {
            let out = super::super::expand(v.insert, &ctx, super::super::Mode::Plain);
            assert!(!out.text.contains("{{"), "{} stayed literal", v.insert);
        }
    }

    #[test]
    fn search_in_names_and_meanings() {
        assert_eq!(find("").len(), VARS.len());
        assert!(find("{{KM_ofrom}}").iter().all(|v| v.insert.starts_with("{{KM_OFrom}}")));
        assert!(find("clipboard").iter().any(|v| v.insert == "{{KM_Clipboard}}"));
        assert!(find("good morning").iter().any(|v| v.insert == "{{KM_Greeting}}"));
        assert!(find("zzzz").is_empty());
        // a name hit wins over a meaning hit
        assert!(find("{{KM_To").iter().all(|v| v.insert.to_ascii_lowercase().contains("to")));
        assert!(!find("{{KM_To").iter().any(|v| v.insert == "{{KM_Date}}"));
    }
}
