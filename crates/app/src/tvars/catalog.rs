// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Every variable with its group and a short meaning, for the "Insert variable" list
//! and the autocomplete.

use lang::tk;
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

const DATE: &str = tk!("Date and time");
const ORIG: &str = tk!("Original sender");
const TO: &str = tk!("Recipients");
const ME: &str = tk!("Me");
const BOOK: &str = tk!("Address book");
const MAIL: &str = tk!("Mail");
const INSERT: &str = tk!("Insert");
const OTHER: &str = tk!("Other");

/// the example of a signature by name, the list puts the real names in its place
pub(crate) const SIG_BY_NAME: &str = "{{KM_Signature:\"Name\"}}";

pub(crate) const VARS: [Var; 48] = [
    v(DATE, "{{KM_Date}}", tk!("Today, as in the regional settings")),
    v(DATE, "{{KM_Time}}", tk!("The time now")),
    v(DATE, "{{KM_DayOfWeek}}", tk!("The day of the week")),
    v(DATE, "{{KM_Year}}", tk!("The year")),
    v(DATE, "{{KM_Week}}", tk!("The week number (ISO)")),
    v(DATE, "{{KM_DateFormat=\"dd-MM-yyyy\"}}", tk!("Today in an own pattern")),
    v(DATE, "{{KM_ODate}}", tk!("The date of the original mail")),
    v(DATE, "{{KM_OTime}}", tk!("The time of the original mail")),
    v(ORIG, "{{KM_OFromName}}", tk!("Name of the sender")),
    v(ORIG, "{{KM_OFromFName}}", tk!("First name of the sender")),
    v(ORIG, "{{KM_OFromLName}}", tk!("Last name of the sender")),
    v(ORIG, "{{KM_OFromAddr}}", tk!("Address of the sender")),
    v(ORIG, "{{KM_OFromDomain}}", tk!("Domain of the sender")),
    v(TO, "{{KM_ToName}}", tk!("Name of the first recipient")),
    v(TO, "{{KM_ToFName}}", tk!("First name of the first recipient")),
    v(TO, "{{KM_ToLName}}", tk!("Last name of the first recipient")),
    v(TO, "{{KM_ToAddr}}", tk!("Address of the first recipient")),
    v(TO, "{{KM_ToList}}", tk!("All recipients")),
    v(TO, "{{KM_CCList}}", tk!("All Cc recipients")),
    v(ME, "{{KM_MyName}}", tk!("Your name")),
    v(ME, "{{KM_MyFName}}", tk!("Your first name")),
    v(ME, "{{KM_MyAddr}}", tk!("Your address")),
    v(ME, "{{KM_MyTitle}}", tk!("Your job title")),
    v(ME, "{{KM_MyCompany}}", tk!("Your company")),
    v(ME, "{{KM_MyPhone}}", tk!("Your phone")),
    v(BOOK, "{{KM_ABToFName}}", tk!("First name of the recipient, from People")),
    v(BOOK, "{{KM_ABToLName}}", tk!("Last name of the recipient, from People")),
    v(BOOK, "{{KM_ABOFromFName}}", tk!("First name of the sender, from People")),
    v(BOOK, "{{KM_ABOFromLName}}", tk!("Last name of the sender, from People")),
    v(MAIL, "{{KM_Subj}}", tk!("Subject without RE: and FW:")),
    v(MAIL, "{{KM_OSubject}}", tk!("Subject of the original mail")),
    v(MAIL, "{{KM_Quotes}}", tk!("The original mail as a quote")),
    v(MAIL, "{{KM_Quotes=\"text\"}}", tk!("This text as a quote")),
    v(MAIL, "{{KM_Text}}", tk!("The original text, without quote marks")),
    v(MAIL, "{{KM_AttachNames}}", tk!("Names of the attachments")),
    v(MAIL, "{{KM_MsgSize}}", tk!("Size of the original mail")),
    v(INSERT, "{{KM_Cursor}}", tk!("The cursor goes here")),
    v(INSERT, "{{KM_Clipboard}}", tk!("What is on the clipboard")),
    v(INSERT, "{{KM_Signature}}", tk!("Your signature")),
    v(INSERT, SIG_BY_NAME, tk!("The signature with this name")),
    v(INSERT, "{{KM_Template=\"name\"}}", tk!("Another template")),
    v(OTHER, "{{KM_AccountName}}", tk!("Name of the account")),
    v(OTHER, "{{KM_Priority=\"High\"}}", tk!("Importance: High, Normal or Low")),
    v(OTHER, "{{KM_Blank}}", tk!("An empty line")),
    v(OTHER, "{{KM_Clear}}", tk!("Clears the template text before it")),
    v(OTHER, "{{KM_Greeting}}", tk!("Good morning, afternoon or evening")),
    v(OTHER, "{{KM_Cookie}}", tk!("A random line of your quotes")),
    v(
        OTHER,
        "{{KM_If:\"{{KM_ToFName}}\":\"Hello {{KM_ToFName}},\":\"Hello,\"}}",
        tk!("The second part when the first is not empty, else the third"),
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
        .filter(|v| v.meaning.to_ascii_lowercase().contains(q) || lang::text(v.meaning).to_lowercase().contains(q))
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
