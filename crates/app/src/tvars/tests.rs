// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The engine with a full context: every variable, If, Clear, Cursor, Template.

use chrono::NaiveDate;

use super::*;

fn ctx() -> Ctx {
    let now = NaiveDate::from_ymd_opt(2026, 12, 1)
        .unwrap()
        .and_hms_opt(9, 30, 0)
        .unwrap();
    let received = NaiveDate::from_ymd_opt(2026, 11, 28)
        .unwrap()
        .and_hms_opt(16, 5, 0)
        .unwrap();
    Ctx {
        now,
        orig: Some(Orig {
            from: Person {
                name: "Peeters, Jan".into(),
                addr: "jan.peeters@contoso.be".into(),
            },
            subject: "RE: FW: Offerte".into(),
            received: Some(received),
            text: "Hallo\nTot snel".into(),
            attach_names: vec!["plan.pdf".into(), "foto.jpg".into()],
            size: 2048,
        }),
        to: vec![
            Person {
                name: "Ann Smith".into(),
                addr: "ann@example.com".into(),
            },
            Person {
                name: String::new(),
                addr: "bob@example.com".into(),
            },
        ],
        cc: vec![Person {
            name: "Cid".into(),
            addr: "cid@example.com".into(),
        }],
        subject: "RE: Offerte".into(),
        me: Me {
            name: "Bart Example".into(),
            addr: "bart@example.com".into(),
            title: "Engineer".into(),
            company: "Example NV".into(),
            phone: "+32 1 234".into(),
        },
        book: vec![(
            "jan.peeters@contoso.be".into(),
            "Johannes".into(),
            "Peeters-Book".into(),
        )],
        clipboard: "copied".into(),
        signature: "<div>Bart</div>".into(),
        signatures: vec![
            ("Short".into(), "<div>B.</div>".into()),
            ("Work \"x\"".into(), "<div>Bart, Example NV</div>".into()),
        ],
        templates: vec![
            ("Short".into(), "Kind regards".into()),
            ("Loop".into(), "x{{KM_Template=\"Loop\"}}".into()),
        ],
        account: "Work".into(),
        cookies: "one\n\n two \nthree".into(),
        read_file: Some(Box::new(|p: &str| (p == "/ok").then(|| "file line".to_owned()))),
        seed: 4,
        ..Ctx::default()
    }
}

fn plain(src: &str) -> String {
    expand(src, &ctx(), Mode::Plain).text
}

fn html(src: &str) -> String {
    expand(src, &ctx(), Mode::Html).text
}

#[test]
fn date_and_time() {
    assert_eq!(plain("{{KM_Date}}"), "1 Dec 2026");
    assert_eq!(plain("{{KM_Time}}"), "09:30");
    assert_eq!(plain("{{KM_DayOfWeek}}"), "Tuesday");
    assert_eq!(plain("{{KM_Year}}"), "2026");
    assert_eq!(plain("{{KM_Week}}"), "49");
    assert_eq!(plain("{{KM_DateFormat=\"dd-MM-yyyy\"}}"), "01-12-2026");
    assert_eq!(plain("{{KM_ODate}} {{KM_OTime}}"), "28 Nov 2026 16:05");
    let mut c = ctx();
    c.h12 = true;
    c.date_style = settings::DateStyle::Numbers;
    assert_eq!(expand("{{KM_Date}} {{KM_Time}}", &c, Mode::Plain).text, "01/12/2026 9:30 AM");
    c.date_style = settings::DateStyle::Us;
    assert_eq!(expand("{{KM_Date}}", &c, Mode::Plain).text, "12/01/2026");
}

#[test]
fn original_sender() {
    assert_eq!(plain("{{KM_OFromName}}"), "Peeters, Jan");
    assert_eq!(plain("{{KM_OFromFName}}|{{KM_OFromLName}}"), "Jan|Peeters");
    assert_eq!(plain("{{KM_OFromAddr}}"), "jan.peeters@contoso.be");
    assert_eq!(plain("{{KM_OFromDomain}}"), "contoso.be");
}

#[test]
fn recipients() {
    assert_eq!(plain("{{KM_ToName}}"), "Ann Smith");
    assert_eq!(plain("{{KM_ToFName}} {{KM_ToLName}}"), "Ann Smith");
    assert_eq!(plain("{{KM_ToAddr}}"), "ann@example.com");
    assert_eq!(plain("{{KM_ToList}}"), "Ann Smith <ann@example.com>, bob@example.com");
    assert_eq!(plain("{{KM_CCList}}"), "Cid <cid@example.com>");
}

#[test]
fn me() {
    assert_eq!(
        plain("{{KM_MyName}}|{{KM_MyFName}}|{{KM_MyAddr}}|{{KM_MyTitle}}|{{KM_MyCompany}}|{{KM_MyPhone}}"),
        "Bart Example|Bart|bart@example.com|Engineer|Example NV|+32 1 234"
    );
    // not known: empty, never "None"
    let c = Ctx::default();
    assert_eq!(expand("[{{KM_MyTitle}}]", &c, Mode::Plain).text, "[]");
}

#[test]
fn address_book_with_fallback() {
    assert_eq!(plain("{{KM_ABOFromFName}} {{KM_ABOFromLName}}"), "Johannes Peeters-Book");
    // not in the book: from the display name
    assert_eq!(plain("{{KM_ABToFName}} {{KM_ABToLName}}"), "Ann Smith");
}

#[test]
fn mail_parts() {
    assert_eq!(plain("{{KM_Subj}}"), "Offerte");
    assert_eq!(plain("{{KM_OSubject}}"), "RE: FW: Offerte");
    assert_eq!(plain("{{KM_Quotes}}"), "> Hallo\n> Tot snel");
    assert_eq!(plain("{{KM_Quotes=\"a\nb\"}}"), "> a\n> b");
    assert_eq!(plain("{{KM_Text}}"), "Hallo\nTot snel");
    assert_eq!(plain("{{KM_AttachNames}}"), "plan.pdf, foto.jpg");
    assert_eq!(plain("{{KM_MsgSize}}"), "2.0 KB");
    let h = html("{{KM_Quotes}}");
    assert!(h.starts_with("<blockquote"));
    assert!(h.contains("Hallo<br>Tot snel"));
}

#[test]
fn inserts() {
    let out = expand("Hi {{KM_Cursor}}!", &ctx(), Mode::Html);
    assert!(out.cursor);
    assert_eq!(out.text, format!("Hi {CURSOR}!"));
    // only the first one counts
    assert_eq!(plain("{{KM_Cursor}}{{KM_Cursor}}").matches(CURSOR).count(), 1);
    assert_eq!(plain("{{KM_Clipboard}}"), "copied");
    assert_eq!(html("{{KM_Signature}}"), "<div>Bart</div>");
    assert_eq!(plain("{{KM_Signature}}"), "Bart");
    assert_eq!(plain("{{KM_Template=\"short\"}}."), "Kind regards.");
    assert_eq!(plain("[{{KM_Template=\"nope\"}}]"), "[]");
}

#[test]
fn template_recursion_stops_at_three() {
    // the top, then two levels of the template: no endless loop
    assert_eq!(plain("{{KM_Template=\"Loop\"}}"), "xx");
}

#[test]
fn other_variables() {
    assert_eq!(plain("{{KM_AccountName}}"), "Work");
    let out = expand("{{KM_Priority=\"High\"}}Text", &ctx(), Mode::Plain);
    assert_eq!(out.priority, Some(Priority::High));
    assert_eq!(out.text, "Text");
    assert_eq!(
        expand("{{KM_Priority=\"low\"}}", &ctx(), Mode::Plain).priority,
        Some(Priority::Low)
    );
    assert_eq!(plain("a{{KM_Blank}} b"), "a\n b");
    assert_eq!(html("a{{KM_Blank}}"), "a<br>");
    assert_eq!(plain("{{KM_Greeting}}"), "Good morning");
    let mut c = ctx();
    c.lang = Lang::Nl;
    assert_eq!(expand("{{KM_Greeting}}", &c, Mode::Plain).text, "Goedemorgen");
}

#[test]
fn clear_takes_everything_before_it() {
    assert_eq!(plain("old text {{KM_Cursor}} here{{KM_Clear}} new"), " new");
    let out = expand("x{{KM_Cursor}}{{KM_Clear}} y", &ctx(), Mode::Plain);
    assert!(!out.cursor);
}

#[test]
fn cookies_from_the_list_and_a_file() {
    // seed 4 over three lines (the empty one does not count): the second
    assert_eq!(plain("{{KM_Cookie}}"), "two");
    assert_eq!(plain("{{KM_Cookie=\"/ok\"}}"), "file line");
    assert_eq!(plain("[{{KM_Cookie=\"/etc/passwd\"}}]"), "[]");
    let c = Ctx::default();
    assert_eq!(expand("[{{KM_Cookie}}]", &c, Mode::Plain).text, "[]");
}

#[test]
fn if_then_else() {
    let src = "{{KM_If:\"{{KM_ToFName}}\":\"Hello {{KM_ToFName}},\":\"Hello,\"}}";
    assert_eq!(plain(src), "Hello Ann,");
    assert_eq!(plain("{{KM_If:\"{{KM_MyTitle}}\":\"yes\":\"no\"}}"), "yes");
    let c = Ctx::default();
    assert_eq!(expand(src, &c, Mode::Plain).text, "Hello,");
    // no else: nothing
    assert_eq!(expand("[{{KM_If:\"\":\"x\"}}]", &c, Mode::Plain).text, "[]");
    // an argument with a variable that has quotes of its own
    assert_eq!(
        plain("{{KM_If:\"{{KM_Year}}\":\"{{KM_DateFormat=\"yyyy\"}}!\":\"no\"}}"),
        "2026!"
    );
    // in html the quotes come as &quot;
    assert_eq!(
        html("{{KM_If:&quot;{{KM_ToFName}}&quot;:&quot;Hi&quot;:&quot;Hello&quot;}}"),
        "Hi"
    );
}

#[test]
fn unknown_stays_and_case_does_not_matter() {
    assert_eq!(plain("{{KM_Nothing}} here"), "{{KM_Nothing}} here");
    assert_eq!(plain("{{km_date}}"), "1 Dec 2026");
    assert_eq!(plain("{{KM_DATE}}"), "1 Dec 2026");
    assert_eq!(plain("{{other}} and {{ x }}"), "{{other}} and {{ x }}");
    assert_eq!(plain("open {{KM_Date"), "open {{KM_Date");
    assert_eq!(plain("no vars"), "no vars");
}

#[test]
fn escaped_braces_stay() {
    assert_eq!(plain("\\{{KM_Date}} is {{KM_Year}}"), "{{KM_Date}} is 2026");
}

#[test]
fn html_values_are_escaped() {
    let mut c = ctx();
    c.clipboard = "<b>x</b> & y\nz".into();
    assert_eq!(
        expand("{{KM_Clipboard}}", &c, Mode::Html).text,
        "&lt;b&gt;x&lt;/b&gt; &amp; y<br>z"
    );
    assert_eq!(html("{{KM_DateFormat=&quot;yyyy&quot;}}"), "2026");
}

#[test]
fn last_first_names_everywhere() {
    let mut c = ctx();
    c.to = vec![Person {
        name: "Smith, Ann".into(),
        addr: "ann@example.com".into(),
    }];
    assert_eq!(expand("{{KM_ToFName}}/{{KM_ToLName}}", &c, Mode::Plain).text, "Ann/Smith");
    c.me.name = "Doe, John".into();
    assert_eq!(expand("{{KM_MyFName}}", &c, Mode::Plain).text, "John");
}

#[test]
fn has_vars_is_cheap_and_right() {
    assert!(has_vars("a {{km_x}}"));
    assert!(!has_vars("plain {{x}}"));
}

#[test]
fn signature_by_name() {
    // case does not matter, both forms work
    assert_eq!(html("{{KM_Signature:\"short\"}}"), "<div>B.</div>");
    assert_eq!(html("{{KM_Signature=\"SHORT\"}}"), "<div>B.</div>");
    assert_eq!(plain("{{KM_Signature:\" Short \"}}"), "B.");
    // a quote in the name
    assert_eq!(plain("{{KM_Signature:\"work \\\"x\\\"\"}}"), "Bart, Example NV");
    // in html the quotes can be escaped
    assert_eq!(html("{{KM_Signature:&quot;Short&quot;}}"), "<div>B.</div>");
    // unknown name: nothing, not the default one
    assert_eq!(plain("[{{KM_Signature:\"nope\"}}]"), "[]");
    // the plain one is still the template or account signature
    assert_eq!(plain("{{KM_Signature}}"), "Bart");
    // two parts is not a signature
    assert_eq!(plain("{{KM_Signature:\"a\":\"b\"}}"), "{{KM_Signature:\"a\":\"b\"}}");
}

#[test]
fn deep_and_endless_ifs_come_to_an_end() {
    let nest = |n: usize| {
        let mut t = "x".to_owned();
        for _ in 0..n {
            t = format!("{{{{KM_If:\"1\":\"{t}\"}}}}");
        }
        t
    };
    assert_eq!(plain(&nest(10)), "x");
    // deeper stays text, and it takes no time
    let t0 = std::time::Instant::now();
    assert!(plain(&nest(4000)).contains("KM_If"));
    // ifs that never close
    plain(&"{{KM_If:\"".repeat(20_000));
    assert!(t0.elapsed() < std::time::Duration::from_secs(20));
}
