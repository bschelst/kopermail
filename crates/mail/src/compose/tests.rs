// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

use super::*;
use super::recipients::pick_reply_recipients;
use super::uploads::file_json;
use super::server::{can_send, with_pictures};
use crate::actions::tests::{Recorder, block_on};

#[test]
fn an_alias_goes_along_as_from() {
    let d = Draft { from: Some("\"Info Desk\" <info@example.com>".into()), ..Draft::default() };
    let p = patch_json(&d, &DraftRef::default()).unwrap();
    assert_eq!(p["From"]["EmailAddress"]["Address"], "info@example.com");
    assert_eq!(p["From"]["EmailAddress"]["Name"], "Info Desk");
    assert!(patch_json(&Draft::default(), &DraftRef::default()).unwrap().get("From").is_none());
    let bad = Draft { from: Some("not an address".into()), ..Draft::default() };
    assert!(patch_json(&bad, &DraftRef::default()).is_err());
}

#[test]
fn a_reopened_draft_gets_its_pictures_back() {
    let info = |id: &str, name: &str, size: u64, cid: Option<&str>| {
        crate::attachments::AttachmentInfo {
            id: id.into(),
            name: name.into(),
            content_type: "image/png".into(),
            size,
            inline: cid.is_some(),
            is_item: false,
            content_id: cid.map(str::to_owned),
            link: None,
        }
    };
    let list = vec![
        info("a1", "drawing1.png", 900, Some("drawing1.5@kopermail")),
        info("a2", "plan.pdf", 5000, None),
    ];
    let pics = || vec![crate::attachments::InlineFile {
        cid: "drawing1.5@kopermail".into(),
        name: "drawing1.png".into(),
        content_type: "image/png".into(),
        bytes: vec![1; 700],
    }];
    let shown = |body: &str| Draft { body: body.into(), ..Draft::default() };
    let text = r#"<img src="cid:drawing1.5@kopermail">"#;
    let (d, up) = with_pictures(shown(text), list.clone(), pics());
    assert_eq!(d.attachments.len(), 1);
    assert_eq!(d.attachments[0].inline_id.as_deref(), Some("drawing1.5@kopermail"));
    // the server size of the picture is its byte size now, so a save does not
    // upload it again, the pdf keeps the size the server gave
    assert_eq!(up.iter().map(|u| u.size).collect::<Vec<_>>(), vec![700, 5000]);
    // known by its content, the pdf is only on the server
    assert_eq!(up[0].hash, Some(d.attachments[0].content_key()));
    assert_eq!(up[1].hash, None);
    // the text writes the id a other way: the picture gets that id, the editor needs it
    let (d, _) = with_pictures(shown(r#"<img src="cid:drawing1.5%40kopermail">"#), list.clone(), pics());
    assert_eq!(d.attachments[0].inline_id.as_deref(), Some("drawing1.5%40kopermail"));
    // marked inline, but the text does not show it or only a longer id: it has a chip
    for body in ["", r#"<img src="cid:drawing1.5@kopermail2">"#, "about cid:drawing1.5@kopermail"] {
        let (d, up) = with_pictures(shown(body), list.clone(), pics());
        assert!(d.attachments.is_empty(), "{body}");
        assert_eq!((up[0].size, up[0].hash), (900, None));
    }
    // not inline and not in the text: a normal file with a content id, it stays on the
    // server list so it has a chip
    let mut as_file = list;
    as_file[0].inline = false;
    let (d, up) = with_pictures(Draft::default(), as_file.clone(), pics());
    assert!(d.attachments.is_empty());
    assert_eq!((up[0].size, up[0].hash), (900, None));
    let r = DraftRef { uploaded: up, ..DraftRef::default() };
    assert_eq!(only_on_server(&d, &r), ["drawing1.png", "plan.pdf"]);
    // the text shows it: a picture, also without the inline mark
    let body = r#"<img src="cid:drawing1.5@kopermail">"#.to_owned();
    let (d, _) = with_pictures(Draft { body, ..Draft::default() }, as_file, pics());
    assert_eq!(d.attachments.len(), 1);
}

#[test]
fn a_save_skips_what_is_no_address_yet() {
    let d = Draft {
        to: vec!["Ann <ann@x.com>".into(), "bart".into()],
        cc: vec!["half@".into()],
        bcc: vec!["bob@y.org".into()],
        ..Draft::default()
    }
    .for_saving();
    assert_eq!(d.to, vec!["Ann <ann@x.com>".to_owned()]);
    assert!(d.cc.is_empty());
    assert_eq!(d.bcc, vec!["bob@y.org".to_owned()]);
}

fn draft() -> Draft {
    Draft {
        to: vec!["Ann <ann@example.com>".into()],
        cc: vec!["bob@example.com".into()],
        subject: "Hi".into(),
        body: "<b>Hello</b>".into(),
        html: true,
        importance: Importance::High,
        read_receipt: true,
        ..Draft::default()
    }
}

fn file(name: &str, size: usize) -> Attachment {
    Attachment {
        name: name.into(),
        content_type: "application/octet-stream".into(),
        bytes: vec![0; size],
        inline_id: None,
    }
}

#[test]
fn address_parsing() {
    assert_eq!(
        bare_address("Ann <ann@example.com>"),
        Some("ann@example.com")
    );
    assert_eq!(bare_address(" bob@example.com "), Some("bob@example.com"));
    for bad in [
        "bob",
        "@x.com",
        "a@b",
        "a@.com",
        "a b@x.com",
        "a@x.com>",
        "a@x\u{7}.com",
    ] {
        assert_eq!(bare_address(bad), None, "{bad}");
    }
    assert_eq!(
        split_addresses("a@x.com; b@x.com, ,"),
        ["a@x.com", "b@x.com"]
    );
}

#[test]
fn reply_goes_to_sender_and_reply_all_skips_me() {
    let v = json!({
        "From": {"EmailAddress": {"Name": "Ann", "Address": "ann@x.com"}},
        "ToRecipients": [
            {"EmailAddress": {"Name": "Me", "Address": "ME@x.com"}},
            {"EmailAddress": {"Name": "Bob", "Address": "bob@x.com"}}
        ],
        "CcRecipients": [
            {"EmailAddress": {"Name": "Cy", "Address": "cy@x.com"}},
            {"EmailAddress": {"Name": "Bob", "Address": "bob@x.com"}}
        ],
        "ReplyTo": []
    });
    let (to, cc) = pick_reply_recipients(&v, false, "me@x.com");
    assert_eq!(to, vec!["Ann <ann@x.com>"]);
    assert!(cc.is_empty());
    let (to, cc) = pick_reply_recipients(&v, true, "me@x.com");
    assert_eq!(to, vec!["Ann <ann@x.com>", "Bob <bob@x.com>"]);
    assert_eq!(cc, vec!["Cy <cy@x.com>"]);
    let with_reply_to = json!({
        "From": {"EmailAddress": {"Address": "noreply@x.com"}},
        "ReplyTo": [{"EmailAddress": {"Name": "Desk", "Address": "desk@x.com"}}]
    });
    assert_eq!(
        pick_reply_recipients(&with_reply_to, false, "").0,
        vec!["Desk <desk@x.com>"]
    );
}

#[test]
fn who_was_taken_off_stays_off_and_the_reply_to_stays() {
    let v = |l: &[&str]| l.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>();
    let r = DraftRef {
        server_to: v(&["List <reply@x.com>", "Carol <Carol@x.com>"]),
        server_cc: v(&["dan@x.com"]),
        ..DraftRef::default()
    };
    let d = Draft {
        recipients_off: v(&["carol@x.com", "dan@x.com"]),
        ..Draft::default()
    };
    assert_eq!(super::recipients::final_recipients(&d, &r), (v(&["List <reply@x.com>"]), vec![]));
    // moved to bcc: not in to or cc again
    let hidden = Draft { bcc: v(&["Dan <DAN@x.com>"]), ..Draft::default() };
    assert_eq!(super::recipients::final_recipients(&hidden, &r).1, Vec::<String>::new());
    // typed again: it goes along
    let d = Draft { cc: v(&["dan@x.com"]), ..d };
    assert_eq!(super::recipients::final_recipients(&d, &r).1, v(&["dan@x.com"]));
}

#[test]
fn patch_has_html_options_and_merged_recipients() {
    let r = DraftRef {
        server_to: vec!["Ann <ANN@example.com>".into(), "zed@example.com".into()],
        server_subject: "RE: x".into(),
        ..DraftRef::default()
    };
    let d = Draft {
        subject: String::new(),
        sensitivity: Sensitivity::Confidential,
        send_at: Some(1_800_000_000),
        categories: vec!["Red".into()],
        ..draft()
    };
    let p = patch_json(&d, &r).unwrap();
    let to: Vec<_> = p["ToRecipients"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["EmailAddress"]["Address"].as_str().unwrap().to_owned())
        .collect();
    assert_eq!(to, ["ANN@example.com", "zed@example.com"]);
    assert_eq!(p["Subject"], "RE: x");
    assert_eq!(p["Body"]["ContentType"], "HTML");
    assert!(
        p["Body"]["Content"]
            .as_str()
            .unwrap()
            .contains("<b>Hello</b>")
    );
    assert_eq!(p["Importance"], "High");
    assert_eq!(p["Categories"][0], "Red");
    let props = p["SingleValueExtendedProperties"].as_array().unwrap();
    assert_eq!(props[0]["Value"], "3");
    assert_eq!(props[1]["Value"], "2027-01-15T08:00:00Z");
}

#[test]
fn text_mail_stays_text_and_reply_quotes() {
    let plain = Draft {
        html: false,
        body: "a<b".into(),
        ..draft()
    };
    let p = patch_json(&plain, &DraftRef::default()).unwrap();
    assert_eq!(p["Body"], json!({"ContentType": "Text", "Content": "a<b"}));
    let r = DraftRef {
        quoted_html: "<html><body><p>old</p></body></html>".into(),
        ..DraftRef::default()
    };
    let p = patch_json(&plain, &r).unwrap();
    let html = p["Body"]["Content"].as_str().unwrap();
    assert!(html.contains("a&lt;b") && html.find("a&lt;b") < html.find("old"));
}

#[test]
fn a_big_file_goes_in_pieces() {
    let api = crate::testkit::Routes::new(vec![
        (
            "/api/beta/me/messages/d1/attachments/createUploadSession",
            Ok(json!({"UploadUrl": "https://outlook.office.com/api/up/1"})),
        ),
        ("https://outlook.office.com/api/up/1", Ok(Value::Null)),
    ]);
    let a = file("big.bin", 4_500_000);
    let up = block_on(upload(&api, "d1", &a, true)).unwrap();
    assert_eq!(up.size, 4_500_000);
    let calls = api.calls.lock().unwrap();
    let pieces: Vec<&String> = calls
        .iter()
        .filter(|c| c.method == Method::Put)
        .map(|c| &c.path)
        .collect();
    // 4.5 MB in pieces of 1966080: three pieces
    assert_eq!(pieces.len(), 3);
}

#[test]
fn bad_input_is_refused() {
    let bad = Draft {
        to: vec!["nope".into()],
        ..draft()
    };
    assert!(patch_json(&bad, &DraftRef::default()).is_err());
    // a big file is fine (it goes in pieces), too much together is not
    assert!(check_attachments(&[file("big", MAX_ATTACHMENT_BYTES + 1)], &[], ItemCopies::new(&[], None)).is_ok());
    let many: Vec<_> = (0..9)
        .map(|i| file(&format!("f{i}"), MAX_ATTACHMENT_BYTES))
        .collect();
    assert!(check_attachments(&many, &[], ItemCopies::new(&[], None)).is_err());
    assert!(check_attachments(&[file("ok", 10)], &[], ItemCopies::new(&[], None)).is_ok());
    let empty = Draft {
        to: vec![],
        cc: vec![],
        ..draft()
    };
    assert!(can_send(&ComposeKind::New, &empty, &DraftRef::default()).is_err());
    assert!(
        can_send(
            &ComposeKind::Forward("m".into()),
            &empty,
            &DraftRef::default()
        )
        .is_err()
    );
    let reply = DraftRef {
        server_to: vec!["a@x.com".into()],
        ..DraftRef::default()
    };
    assert!(can_send(&ComposeKind::Reply("m".into()), &empty, &reply).is_ok());
}

#[test]
fn send_flow_creates_patches_uploads_and_sends() {
    let api = Recorder {
        answer: Some(
            json!({"Id": "d/1", "Body": {"ContentType": "HTML", "Content": "<body>q</body>"},
            "ToRecipients": [{"EmailAddress": {"Address": "s@x.com"}}], "Subject": "RE: hi"}),
        ),
        ..Default::default()
    };
    let d = Draft {
        attachments: vec![file("../a.txt", 2)],
        ..draft()
    };
    block_on(send(&api, &ComposeKind::Reply("m1".into()), &d, None)).unwrap();
    let calls = api.calls.lock().unwrap();
    let paths: Vec<_> = calls.iter().map(|c| (c.method, c.path.as_str())).collect();
    assert_eq!(
        paths,
        [
            (Method::Post, "/api/beta/me/messages/m1/createreply"),
            (Method::Patch, "/api/beta/me/messages/d%2F1"),
            (Method::Post, "/api/beta/me/messages/d%2F1/attachments"),
            (Method::Post, "/api/beta/me/messages/d%2F1/send"),
        ]
    );
    assert_eq!(calls[2].body.as_ref().unwrap()["Name"], "a.txt");
    assert_eq!(calls[2].body.as_ref().unwrap()["ContentBytes"], "AAA=");
}

#[test]
fn inline_pictures_and_links() {
    let pic = Attachment {
        name: "logo.png".into(),
        content_type: "image/png".into(),
        bytes: vec![1],
        inline_id: Some("img1@kopermail".into()),
    };
    let j = file_json(&pic, true);
    assert_eq!(
        (j["IsInline"].clone(), j["ContentId"].clone()),
        (json!(true), json!("img1@kopermail"))
    );
    assert!(file_json(&pic, false).get("IsInline").is_none());

    let l = LinkAttachment::new(
        "https://contoso-my.sharepoint.com/personal/a/Doc.docx?web=1",
        "",
    )
    .unwrap();
    assert_eq!(
        (l.name.as_str(), l.provider()),
        ("Doc.docx", "oneDriveBusiness")
    );
    assert!(LinkAttachment::new("http://x/y", "y").is_err());
    assert!(LinkAttachment::new("javascript:alert(1)", "y").is_err());
    let d = with_link_list(&draft(), &[&l]);
    assert!(d.body.contains("<a href=\"https://contoso-my"));

    let api = Recorder {
        answer: Some(json!({"Id": "d1"})),
        ..Default::default()
    };
    let d = Draft {
        links: vec![l],
        ..draft()
    };
    block_on(save(&api, &ComposeKind::New, &d, None)).unwrap();
    let calls = api.calls.lock().unwrap();
    let link = calls.iter().find(|c| {
        c.body.as_ref().is_some_and(|b| {
            b["@odata.type"] == "#Microsoft.OutlookServices.ReferenceAttachment"
        })
    });
    assert_eq!(link.unwrap().body.as_ref().unwrap()["Permission"], "view");
}

#[test]
fn second_save_does_not_upload_again_and_removes() {
    let api = Recorder {
        answer: Some(json!({"Id": "att1"})),
        ..Default::default()
    };
    let d = Draft {
        attachments: vec![file("a.txt", 2)],
        ..draft()
    };
    let mut r = block_on(save(&api, &ComposeKind::New, &d, None)).unwrap();
    r.remove.push("old".into());
    let r = block_on(save(&api, &ComposeKind::New, &d, Some(r))).unwrap();
    let calls = api.calls.lock().unwrap();
    let uploads = calls
        .iter()
        .filter(|c| c.path.ends_with("/attachments"))
        .count();
    assert_eq!(uploads, 1);
    assert!(
        calls
            .iter()
            .any(|c| c.method == Method::Delete && c.path.ends_with("/attachments/old"))
    );
    assert_eq!(r.uploaded.len(), 1);
}

#[test]
fn a_comma_in_a_name_does_not_split_the_address() {
    assert_eq!(
        split_addresses(
            "Van Wijhe, Ingrid <ingrid@x.com>; Walter <walter@y.com>, c@z.com"
        ),
        vec![
            "Van Wijhe, Ingrid <ingrid@x.com>",
            "Walter <walter@y.com>",
            "c@z.com"
        ]
    );
    assert_eq!(
        split_addresses("\"Peeters, An\" <an@x.com>, b@x.com"),
        vec!["\"Peeters, An\" <an@x.com>", "b@x.com"]
    );
    assert_eq!(split_addresses("a@x.com,b@x.com"), vec!["a@x.com", "b@x.com"]);
}

#[test]
fn the_outbox_mark_goes_on_the_draft() {
    let mark = "6b1f8f3e-2c4a-4d8e-9a57-3f1c0e7d5b21";
    let d = Draft {
        outbox_id: Some(mark.into()),
        ..Draft::default()
    };
    let p = patch_json(&d, &DraftRef::default()).unwrap();
    let props = p["SingleValueExtendedProperties"].as_array().unwrap();
    assert!(
        props
            .iter()
            .any(|x| x["PropertyId"] == crate::OUTBOX_MARK_PROP && x["Value"] == mark)
    );
    // a odd mark never goes to the server
    let bad = Draft {
        outbox_id: Some("x'".into()),
        ..Draft::default()
    };
    let p = patch_json(&bad, &DraftRef::default()).unwrap();
    assert_eq!(
        p["SingleValueExtendedProperties"].as_array().unwrap().len(),
        1
    );
}

#[test]
fn a_reply_to_a_mail_that_is_gone_goes_as_a_new_mail() {
    // the original was moved or deleted before the outbox sent the reply
    let api = crate::testkit::Routes::new(vec![
        ("/api/beta/me/messages/m1/createreplyall", Err(404)),
        ("/api/beta/me/messages", Ok(json!({"Id": "n1"}))),
    ]);
    let d = Draft {
        subject: "RE: Case".into(),
        exact_recipients: true,
        ..draft()
    };
    block_on(send(&api, &ComposeKind::ReplyAll("m1".into()), &d, None)).unwrap();
    assert_eq!(
        api.paths(),
        [
            "/api/beta/me/messages/m1/createreplyall",
            "/api/beta/me/messages",
            "/api/beta/me/messages/n1",
            "/api/beta/me/messages/n1/send",
        ]
    );
    let calls = api.calls.lock().unwrap();
    let patch = calls[2].body.as_ref().unwrap();
    assert_eq!(patch["Subject"], "RE: Case");
    assert_eq!(patch["ToRecipients"][0]["EmailAddress"]["Address"], "ann@example.com");
}

#[test]
fn a_reply_without_people_to_a_mail_that_is_gone_says_so_plain() {
    let api = crate::testkit::Routes::new(vec![(
        "/api/beta/me/messages/m1/createreply",
        Err(404),
    )]);
    let d = Draft {
        to: vec![],
        cc: vec![],
        exact_recipients: true,
        ..draft()
    };
    let e = block_on(send(&api, &ComposeKind::Reply("m1".into()), &d, None)).unwrap_err();
    assert!(format!("{e:#}").contains("moved or deleted"), "{e:#}");
    assert_eq!(api.paths(), ["/api/beta/me/messages/m1/createreply"]);
}

#[test]
fn a_reply_where_the_server_would_add_the_sender_is_not_sent_as_new() {
    // exact_recipients false: the sender came from the server, the new mail would miss him
    let api = crate::testkit::Routes::new(vec![(
        "/api/beta/me/messages/m1/createreplyall",
        Err(404),
    )]);
    let d = Draft {
        to: vec![],
        cc: vec![],
        bcc: vec!["me@example.com".into()],
        ..draft()
    };
    let e = block_on(send(&api, &ComposeKind::ReplyAll("m1".into()), &d, None)).unwrap_err();
    assert!(format!("{e:#}").contains("moved or deleted"), "{e:#}");
    assert_eq!(api.paths().len(), 1);
}

#[test]
fn a_forward_of_a_mail_that_is_gone_is_not_sent_without_its_files() {
    let api = crate::testkit::Routes::new(vec![(
        "/api/beta/me/messages/m1/createforward",
        Err(404),
    )]);
    let e = block_on(send(&api, &ComposeKind::Forward("m1".into()), &draft(), None)).unwrap_err();
    assert!(format!("{e:#}").contains("moved or deleted"), "{e:#}");
    assert_eq!(api.paths().len(), 1);
}

#[test]
fn a_saved_draft_that_is_gone_is_made_again_and_sent() {
    // the outbox kept the id of a draft that is not on the server any more
    let api = crate::testkit::Routes::new(vec![
        ("/api/beta/me/messages/old", Err(404)),
        ("/api/beta/me/messages/m1/createreplyall", Err(404)),
        ("/api/beta/me/messages", Ok(json!({"Id": "n1"}))),
    ]);
    let d = Draft {
        subject: "RE: Case".into(),
        exact_recipients: true,
        ..draft()
    };
    let old = DraftRef {
        id: "old".into(),
        ..DraftRef::default()
    };
    block_on(send(&api, &ComposeKind::ReplyAll("m1".into()), &d, Some(old))).unwrap();
    assert_eq!(
        api.paths(),
        [
            "/api/beta/me/messages/old",
            "/api/beta/me/messages/old?$select=Id",
            "/api/beta/me/messages/m1/createreplyall",
            "/api/beta/me/messages",
            "/api/beta/me/messages/n1",
            "/api/beta/me/messages/n1/send",
        ]
    );
}

#[test]
fn a_lost_draft_is_not_made_again_without_a_file_that_was_only_there() {
    let routes = || {
        crate::testkit::Routes::new(vec![
            ("/api/beta/me/messages/old", Err(404)),
            ("/api/beta/me/messages", Ok(json!({"Id": "n1"}))),
        ])
    };
    let up = UploadedAttachment { id: "a".into(), name: "Budget".into(), size: 9000, hash: None, link: None };
    let old = DraftRef { id: "old".into(), uploaded: vec![up], ..DraftRef::default() };
    let api = routes();
    let e = block_on(send(&api, &ComposeKind::New, &draft(), Some(old.clone()))).unwrap_err();
    assert!(e.to_string().contains("Budget"), "{e:#}");
    assert!(!api.paths().iter().any(|p| p.ends_with("/send")));
    // the user took the file off: it goes again
    let old = DraftRef { uploaded: Vec::new(), ..old };
    block_on(send(&routes(), &ComposeKind::New, &draft(), Some(old))).unwrap();
}

#[test]
fn a_file_only_on_the_server_is_known_by_name() {
    let up = |id: &str| UploadedAttachment { id: id.into(), name: "Budget".into(), size: 9000, hash: None, link: None };
    let copy = file("Budget.eml", 20);
    let d = Draft { item_copies: vec![copy.content_key()], attachments: vec![copy], ..draft() };
    let mut r = DraftRef { uploaded: vec![up("a")], ..DraftRef::default() };
    assert!(only_on_server(&d, &r).is_empty());
    // one local file is one mail, not all with that name
    r.uploaded.push(up("b"));
    assert_eq!(only_on_server(&d, &r), ["Budget"]);
    // on the remove list it does not go out, so it is not missed
    r.remove.push("b".into());
    assert!(only_on_server(&d, &r).is_empty());
    // a picture that went up from here and is deleted in the text is not missed
    let pic = UploadedAttachment { id: "p".into(), name: "image001.png".into(), size: 70, hash: Some(7), link: None };
    let r = DraftRef { uploaded: vec![pic], ..DraftRef::default() };
    assert!(only_on_server(&draft(), &r).is_empty());
    // the copy of a mail does not take the entry of a own file with that name
    let (copy, own) = (file("Budget.eml", 20), file("Budget", 200));
    let sized = |id: &str, size: u64, hash| UploadedAttachment { id: id.into(), name: "Budget".into(), size, hash, link: None };
    let d = Draft { item_copies: vec![copy.content_key()], attachments: vec![copy, own], ..draft() };
    let r = DraftRef { uploaded: vec![sized("a", 200, None), sized("b", 9000, None)], ..DraftRef::default() };
    assert!(only_on_server(&d, &r).is_empty());
    // also when the own file has the same name and size as the copy
    let (copy, mut own) = (file("Budget.eml", 200), file("Budget.eml", 200));
    own.bytes[0] ^= 1;
    let d = Draft { item_copies: vec![copy.content_key()], attachments: vec![copy, own], ..draft() };
    let exact = UploadedAttachment { name: "Budget.eml".into(), ..sized("a", 200, None) };
    let r = DraftRef { uploaded: vec![exact, sized("b", 9000, None)], ..DraftRef::default() };
    assert!(only_on_server(&d, &r).is_empty());
    // a picture has its own entry, the file with the same name and size is still missed
    let pic = file("Budget", 200);
    let mine = sized("p", 200, Some(pic.content_key()));
    let r = DraftRef { uploaded: vec![sized("a", 200, None), mine], ..DraftRef::default() };
    assert_eq!(only_on_server(&Draft { attachments: vec![pic], ..draft() }, &r), ["Budget"]);
    // a cloud link is no file, also when the user took the link off
    let link = UploadedAttachment { id: "l".into(), name: "Doc.docx".into(), size: 0, hash: None, link: None };
    let r = DraftRef { uploaded: vec![link], ..DraftRef::default() };
    assert!(only_on_server(&draft(), &r).is_empty());
}

#[test]
fn a_saved_draft_that_is_still_there_is_not_made_twice() {
    // the patch broke with a 404 but the draft answers: no second draft
    let api = crate::testkit::Routes::new(vec![
        ("/api/beta/me/messages/old?", Ok(json!({"Id": "old"}))),
        ("/api/beta/me/messages/old", Err(404)),
    ]);
    let old = DraftRef {
        id: "old".into(),
        ..DraftRef::default()
    };
    let d = Draft {
        exact_recipients: true,
        ..draft()
    };
    assert!(block_on(send(&api, &ComposeKind::Reply("m1".into()), &d, Some(old))).is_err());
    assert_eq!(api.paths().len(), 2);
}

fn with_bytes(name: &str, bytes: &[u8]) -> Attachment {
    Attachment { name: name.into(), bytes: bytes.to_vec(), ..Attachment::default() }
}

#[test]
fn two_files_with_the_same_name_and_size_both_go() {
    let a = with_bytes("scan.pdf", b"aaaa");
    let b = with_bytes("scan.pdf", b"bbbb");
    assert_ne!(a.content_key(), b.content_key());
    assert_eq!(a.content_key(), with_bytes("scan.pdf", b"aaaa").content_key());
    let new = [a.clone(), b.clone()];
    // one of them went up before: only the other one goes now
    let up = UploadedAttachment { id: "1".into(), name: "scan.pdf".into(), size: 4, hash: Some(a.content_key()), link: None };
    let todo = not_uploaded(&new, std::slice::from_ref(&up), ItemCopies::new(&[], None));
    assert_eq!(todo, [&b]);
    // a server copy (no key) stands for one file, not for both
    let copy = UploadedAttachment { hash: None, ..up };
    assert_eq!(not_uploaded(&new, &[copy], ItemCopies::new(&[], None)).len(), 1);
    assert_eq!(not_uploaded(&new, &[], ItemCopies::new(&[], None)).len(), 2);
}

#[test]
fn a_old_uploaded_row_without_key_still_loads() {
    let u: UploadedAttachment = serde_json::from_str(r#"{"id":"1","name":"a","size":3}"#).unwrap();
    assert_eq!(u.hash, None);
}

#[test]
fn the_files_a_forward_draft_got_from_the_server_count_as_uploaded() {
    let list = crate::attachments::parse_attachment_list(&json!({"value": [
        {"Id": "f1", "Name": "plan.pdf", "Size": 9, "ContentType": "application/pdf"},
        {"Id": "p1", "Name": "logo.png", "Size": 3, "IsInline": true, "ContentId": "c1"},
    ]}));
    let got = super::server::copies_of(list, "");
    assert_eq!(got.len(), 1);
    assert_eq!((got[0].id.as_str(), got[0].size, got[0].hash), ("f1", 9, None));
    // our own copy of that file goes not up again
    let mine = [with_bytes("plan.pdf", &[0; 9])];
    assert!(not_uploaded(&mine, &got, ItemCopies::new(&[], None)).is_empty());
}

#[test]
fn a_attached_mail_the_server_copied_is_the_eml_of_compose() {
    let list = crate::attachments::parse_attachment_list(&json!({"value": [
        {"@odata.type": "#Microsoft.OutlookServices.ItemAttachment",
         "Id": "i1", "Name": "RE: Pending Vendor\tFrom\tSubject", "Size": 255279},
        {"@odata.type": "#Microsoft.OutlookServices.ItemAttachment",
         "Id": "i2", "Name": "Team meeting", "Size": 9000},
    ]}));
    let got = super::server::copies_of(list, "");
    assert!(got.iter().all(|u| u.hash.is_none()));
    // compose made a .eml and a .ics of them, other names and other sizes: still the same
    let mine = [
        with_bytes("RE: Pending Vendor\tFrom\tSubject.eml", &[1; 300]),
        with_bytes("Team meeting.ics", &[2; 40]),
    ];
    let keys: Vec<u64> = mine.iter().map(Attachment::content_key).collect();
    let made = ItemCopies::new(&keys, None);
    assert!(not_uploaded(&mine, &got, made).is_empty());
    assert!(got[0].stands_for(&LocalFile::of(&mine[0], made)));
    // a item named with .EML already gets no second .eml, on both sides
    let caps = UploadedAttachment { id: "i3".into(), name: "Old.EML".into(), size: 5000, hash: None, link: None };
    assert!(caps.stands_for(&LocalFile { name: "Old.EML".into(), size: 4100, key: 0, kind: CopyKind::Item }));
    // a other file of the same name is no item copy, that one goes up
    let pdf = [with_bytes("RE: Pending Vendor\tFrom\tSubject.pdf", &[1; 300])];
    assert_eq!(not_uploaded(&pdf, &got, made).len(), 1);
    // and one item copy stands for one file only
    let twice = [mine[0].clone(), mine[0].clone()];
    assert_eq!(not_uploaded(&twice, &got, made).len(), 1);
}

#[test]
fn a_own_eml_with_the_name_of_a_forwarded_mail_still_goes() {
    let list = crate::attachments::parse_attachment_list(&json!({"value": [
        {"@odata.type": "#Microsoft.OutlookServices.ItemAttachment",
         "Id": "i1", "Name": "Budget", "Size": 9000},
    ]}));
    let got = super::server::copies_of(list, "");
    // the user put a own Budget.eml on, compose made no copy of it
    let own = [with_bytes("Budget.eml", &[7; 120])];
    assert_eq!(not_uploaded(&own, &got, ItemCopies::new(&[], None)).len(), 1);
    // it counts for the size limit too, it is not on the server yet
    assert!(!got[0].stands_for(&LocalFile::of(&own[0], ItemCopies::new(&[], None))));
    // the copy compose made of the forwarded one is still the server copy
    let copy = [with_bytes("Budget.eml", &[8; 300])];
    let keys = [copy[0].content_key()];
    assert!(not_uploaded(&copy, &got, ItemCopies::new(&keys, None)).is_empty());
    // a own one next to it: the copy is matched, the own file goes up
    let both = [copy[0].clone(), own[0].clone()];
    let todo = not_uploaded(&both, &got, ItemCopies::new(&keys, None));
    assert_eq!(todo.len(), 1);
    assert_eq!(todo[0].bytes, own[0].bytes);
}

#[test]
fn a_old_row_without_the_copy_keys_still_matches_on_name() {
    let list = crate::attachments::parse_attachment_list(&json!({"value": [
        {"@odata.type": "#Microsoft.OutlookServices.ItemAttachment",
         "Id": "i1", "Name": "Budget", "Size": 9000},
    ]}));
    let got = super::server::copies_of(list, "");
    let old = Draft {
        attachments: vec![with_bytes("Budget.eml", &[8; 300])],
        item_keys_old: true,
        ..draft()
    };
    // saved before item_copies existed: the forwarded mail goes not a second time
    assert!(not_uploaded(&old.attachments, &got, ItemCopies::of(&old)).is_empty());
    // a new row and no key: the name alone is not enough
    let new = Draft { item_keys_old: false, ..old.clone() };
    assert_eq!(not_uploaded(&new.attachments, &got, ItemCopies::of(&new)).len(), 1);
}

#[test]
fn only_a_saved_row_without_the_field_is_old() {
    // made in code (the tui, a new mail): never the old name match
    let made = Draft::default();
    assert!(!made.item_keys_old);
    let back: Draft = serde_json::from_value(serde_json::to_value(&made).unwrap()).unwrap();
    assert!(!back.item_keys_old);
    // a row saved before the field existed
    let mut row = serde_json::to_value(&made).unwrap();
    row.as_object_mut().unwrap().remove("item_keys_old");
    let old: Draft = serde_json::from_value(row).unwrap();
    assert!(old.item_keys_old);
    // and it stays old when it is saved again without being opened
    let again: Draft = serde_json::from_value(serde_json::to_value(&old).unwrap()).unwrap();
    assert!(again.item_keys_old);
    // a row of a local test build had the keys under a other flag
    let mut test_row = serde_json::to_value(&made).unwrap();
    let o = test_row.as_object_mut().unwrap();
    o.remove("item_keys_old");
    o.insert("item_keys_kept".into(), json!(true));
    let test: Draft = serde_json::from_value(test_row).unwrap();
    assert!(!test.is_old_row());
    // saved again (the outbox parks it) it stays a row with keys
    let again: Draft = serde_json::from_value(serde_json::to_value(&test).unwrap()).unwrap();
    assert!(!again.is_old_row());
    assert!(serde_json::to_value(&made).unwrap().get("item_keys_kept").is_none());
}

/// Answers like `Recorder`, but a DELETE of a attachment fails with `status`.
struct DeleteFails {
    rec: Recorder,
    status: u16,
}

impl MailApi for DeleteFails {
    async fn get_json(&self, path: &str) -> Result<Value> {
        self.rec.get_json(path).await
    }

    async fn request(&self, req: FetchRequest) -> Result<Option<Value>> {
        let gone = req.method == Method::Delete && req.path.contains("/attachments/");
        let path = req.path.clone();
        let answer = self.rec.request(req).await;
        if gone {
            anyhow::bail!("{path} gave http {}: {{\"error\":{{\"code\":\"ErrorItemNotFound\"}}}}", self.status);
        }
        answer
    }
}

#[test]
fn a_removed_file_that_is_already_gone_does_not_block_the_draft() {
    let api = DeleteFails {
        rec: Recorder { answer: Some(json!({"Id": "att1"})), ..Default::default() },
        status: 404,
    };
    let d = Draft { attachments: vec![file("a.txt", 2)], ..draft() };
    let mut r = block_on(save(&api, &ComposeKind::New, &d, None)).unwrap();
    r.uploaded.push(UploadedAttachment {
        id: "old".into(),
        name: "fw".into(),
        size: 9,
        hash: None,
        link: None,
    });
    r.remove.push("old".into());
    let r = block_on(save(&api, &ComposeKind::New, &d, Some(r))).unwrap();
    assert!(r.remove.is_empty());
    assert!(r.uploaded.iter().all(|u| u.id != "old"));
    // and it goes: the send after the save is made
    block_on(send(&api, &ComposeKind::New, &Draft { to: vec!["a@b.c".into()], ..d.clone() }, Some(r))).unwrap();
    assert!(api.rec.calls.lock().unwrap().iter().any(|c| c.path.ends_with("/send")));
}

#[test]
fn a_other_failure_of_the_remove_still_stops_the_save() {
    let api = DeleteFails {
        rec: Recorder { answer: Some(json!({"Id": "att1"})), ..Default::default() },
        status: 500,
    };
    let d = draft();
    let mut r = block_on(save(&api, &ComposeKind::New, &d, None)).unwrap();
    r.remove = vec!["old".into(), "older".into()];
    assert!(block_on(super::server::update(&api, &mut r, &d)).is_err());
    // nothing forgotten: both are tried again on the next save
    assert_eq!(r.remove, ["old", "older"]);
    assert!(block_on(save(&api, &ComposeKind::New, &d, Some(r))).is_err());
}

#[test]
fn a_forwarded_file_counts_once_for_the_size_limit() {
    let big = with_bytes("plan.pdf", &vec![0; MAX_TOTAL_ATTACHMENT_BYTES / 2 + 1]);
    let copy = UploadedAttachment { id: "f1".into(), name: "plan.pdf".into(), size: big.bytes.len() as u64, hash: None, link: None };
    assert!(super::uploads::check_attachments(std::slice::from_ref(&big), std::slice::from_ref(&copy), ItemCopies::new(&[], None)).is_ok());
}

#[test]
fn the_owa_route_puts_links_in_the_text() {
    let l = LinkAttachment::new("https://contoso-my.sharepoint.com/personal/a/Doc.docx", "Doc.docx").unwrap();
    let d = Draft { links: vec![l], ..draft() };
    let o = super::server::owa_draft(&d);
    assert!(o.links.is_empty());
    assert!(o.body.contains("https://contoso-my.sharepoint.com/personal/a/Doc.docx"));
    let plain = draft();
    assert!(matches!(super::server::owa_draft(&plain), std::borrow::Cow::Borrowed(_)));
}

/// The server lost the old id of a removed file but has it still under a other id
/// (`list` answers the attachment list, None is a failing list).
struct MovedOnServer {
    rec: Recorder,
    list: Option<Value>,
}

impl MailApi for MovedOnServer {
    async fn get_json(&self, path: &str) -> Result<Value> {
        self.rec.get_json(path).await
    }

    async fn request(&self, req: FetchRequest) -> Result<Option<Value>> {
        let path = req.path.clone();
        let delete = req.method == Method::Delete;
        let get = req.method == Method::Get;
        let answer = self.rec.request(req).await;
        if delete && path.ends_with("/attachments/old") {
            anyhow::bail!("{path} gave http 404: {{\"error\":{{\"code\":\"ErrorItemNotFound\"}}}}");
        }
        if get && path.ends_with("/attachments") {
            return match &self.list {
                Some(v) => Ok(Some(v.clone())),
                None => anyhow::bail!("{path} gave http 503: busy"),
            };
        }
        answer
    }
}

fn removed_fw(r: &mut DraftRef) {
    let gone = UploadedAttachment { id: "old".into(), name: "fw.pdf".into(), size: 9, hash: None, link: None };
    r.remove.push(gone.id.clone());
    r.removed.push(gone);
}

fn on_draft(id: &str, name: &str, size: u64) -> crate::attachments::AttachmentInfo {
    crate::attachments::AttachmentInfo {
        id: id.into(),
        name: name.into(),
        content_type: "application/pdf".into(),
        size,
        inline: false,
        is_item: false,
        content_id: None,
        link: None,
    }
}

#[test]
fn a_removed_file_with_a_new_id_on_the_server_is_still_deleted() {
    let list = json!({"value": [
        {"Id": "new", "Name": "fw.pdf", "Size": 9, "ContentType": "application/pdf",
         "@odata.type": "#Microsoft.OutlookServices.FileAttachment", "IsInline": false}
    ]});
    let api = MovedOnServer {
        rec: Recorder { answer: Some(json!({"Id": "att1"})), ..Default::default() },
        list: Some(list),
    };
    let d = draft();
    let mut r = block_on(save(&api, &ComposeKind::New, &d, None)).unwrap();
    removed_fw(&mut r);
    let r = block_on(save(&api, &ComposeKind::New, &d, Some(r))).unwrap();
    assert!(r.remove.is_empty() && r.removed.is_empty());
    let calls = api.rec.calls.lock().unwrap();
    assert!(calls.iter().any(|c| c.method == Method::Delete && c.path.ends_with("/attachments/new")));
}

#[test]
fn a_removed_file_that_can_not_be_checked_stops_the_save() {
    let api = MovedOnServer {
        rec: Recorder { answer: Some(json!({"Id": "att1"})), ..Default::default() },
        list: None,
    };
    let d = draft();
    let mut r = block_on(save(&api, &ComposeKind::New, &d, None)).unwrap();
    removed_fw(&mut r);
    assert!(block_on(super::server::update(&api, &mut r, &d)).is_err());
    // kept for the next try, never sent with a file the user took off
    assert_eq!(r.remove, ["old"]);
    assert_eq!(r.removed.len(), 1);
}

#[test]
fn a_left_over_is_only_a_file_we_do_not_know() {
    use super::server::left_over;
    let gone = UploadedAttachment { id: "old".into(), name: "a.pdf".into(), size: 5, hash: None, link: None };
    let kept = UploadedAttachment { id: "k1".into(), name: "a.pdf".into(), size: 5, hash: None, link: None };
    // the kept file of the same name and size is never taken
    assert_eq!(left_over(&[on_draft("k1", "a.pdf", 5)], std::slice::from_ref(&kept), &gone).unwrap(), None);
    // one more then kept: the unknown one is the left over
    let both = [on_draft("k1", "a.pdf", 5), on_draft("x", "a.pdf", 5)];
    assert_eq!(left_over(&both, std::slice::from_ref(&kept), &gone).unwrap().as_deref(), Some("x"));
    // the kept file lost its id too: x can be the kept or the removed one, no guess
    assert!(left_over(&[on_draft("x", "a.pdf", 5)], std::slice::from_ref(&kept), &gone).is_err());
    // both lost and nothing there: nothing to delete
    assert_eq!(left_over(&[], std::slice::from_ref(&kept), &gone).unwrap(), None);
    // other name or other size is a other file
    let other = [on_draft("x", "a.pdf", 6), on_draft("y", "b.pdf", 5)];
    assert_eq!(left_over(&other, &[], &gone).unwrap(), None);
    // inline pictures are no attachment chip
    let mut pic = on_draft("x", "a.pdf", 5);
    pic.inline = true;
    assert_eq!(left_over(&[pic], &[], &gone).unwrap(), None);
}

#[test]
fn a_kept_file_with_a_new_id_is_never_deleted_for_the_removed_one() {
    let list = json!({"value": [
        {"Id": "new", "Name": "fw.pdf", "Size": 9, "ContentType": "application/pdf",
         "@odata.type": "#Microsoft.OutlookServices.FileAttachment", "IsInline": false}
    ]});
    let api = MovedOnServer {
        rec: Recorder { answer: Some(json!({"Id": "att1"})), ..Default::default() },
        list: Some(list),
    };
    let deleted_new = || {
        let calls = api.rec.calls.lock().unwrap();
        calls.iter().any(|c| c.method == Method::Delete && c.path.ends_with("/attachments/new"))
    };
    let d = draft();
    let mut r = block_on(save(&api, &ComposeKind::New, &d, None)).unwrap();
    removed_fw(&mut r);
    let kept = UploadedAttachment { id: "kept".into(), name: "fw.pdf".into(), size: 9, hash: None, link: None };
    r.uploaded.push(kept.clone());
    let e = block_on(super::server::update(&api, &mut r, &d)).unwrap_err();
    assert!(e.to_string().contains("fw.pdf"), "{e:#}");
    assert!(!deleted_new());
    assert_eq!(r.remove, ["old"]);
    // the user removes the other one too: not blocked any more, the copy goes
    r.remove.push(kept.id.clone());
    r.removed.push(kept);
    block_on(super::server::update(&api, &mut r, &d)).unwrap();
    assert!(deleted_new());
    assert!(r.remove.is_empty());
}

#[test]
fn a_old_draft_without_removed_finds_the_file_in_uploaded() {
    let list = json!({"value": [
        {"Id": "new", "Name": "fw.pdf", "Size": 9, "ContentType": "application/pdf",
         "@odata.type": "#Microsoft.OutlookServices.FileAttachment", "IsInline": false}
    ]});
    let api = MovedOnServer {
        rec: Recorder { answer: Some(json!({"Id": "att1"})), ..Default::default() },
        list: Some(list),
    };
    let d = draft();
    let mut r = block_on(save(&api, &ComposeKind::New, &d, None)).unwrap();
    // a older version kept only the id, the file was still in uploaded
    r.uploaded.push(UploadedAttachment { id: "old".into(), name: "fw.pdf".into(), size: 9, hash: None, link: None });
    r.remove.push("old".into());
    let r = block_on(save(&api, &ComposeKind::New, &d, Some(r))).unwrap();
    assert!(r.remove.is_empty());
    let calls = api.rec.calls.lock().unwrap();
    assert!(calls.iter().any(|c| c.method == Method::Delete && c.path.ends_with("/attachments/new")));
}

/// Both ids of the removed file give 404: the copy went in the mean time. The first
/// list still shows it, the next one not any more.
struct GoneTwice {
    rec: Recorder,
    lists: std::sync::Mutex<Vec<Value>>,
}

impl MailApi for GoneTwice {
    async fn get_json(&self, path: &str) -> Result<Value> {
        self.rec.get_json(path).await
    }

    async fn request(&self, req: FetchRequest) -> Result<Option<Value>> {
        let path = req.path.clone();
        let delete = req.method == Method::Delete;
        let get = req.method == Method::Get;
        let answer = self.rec.request(req).await;
        if delete && (path.ends_with("/attachments/old") || path.ends_with("/attachments/new")) {
            anyhow::bail!("{path} gave http 404: {{\"error\":{{\"code\":\"ErrorItemNotFound\"}}}}");
        }
        if get && path.ends_with("/attachments") {
            let mut lists = self.lists.lock().unwrap();
            let next = if lists.len() > 1 { lists.remove(0) } else { lists[0].clone() };
            return Ok(Some(next));
        }
        answer
    }
}

#[test]
fn a_copy_that_goes_while_it_is_deleted_does_not_fail_the_save() {
    let copy = json!({"value": [
        {"Id": "new", "Name": "fw.pdf", "Size": 9, "ContentType": "application/pdf",
         "@odata.type": "#Microsoft.OutlookServices.FileAttachment", "IsInline": false}
    ]});
    let api = GoneTwice {
        rec: Recorder { answer: Some(json!({"Id": "att1"})), ..Default::default() },
        lists: std::sync::Mutex::new(vec![copy.clone(), json!({"value": []})]),
    };
    let d = draft();
    let mut r = block_on(save(&api, &ComposeKind::New, &d, None)).unwrap();
    removed_fw(&mut r);
    let r = block_on(save(&api, &ComposeKind::New, &d, Some(r))).unwrap();
    assert!(r.remove.is_empty() && r.removed.is_empty());
    // still there after the second 404: the save stops, tried again next time
    let api = GoneTwice {
        rec: Recorder { answer: Some(json!({"Id": "att1"})), ..Default::default() },
        lists: std::sync::Mutex::new(vec![copy]),
    };
    let mut r = block_on(save(&api, &ComposeKind::New, &d, None)).unwrap();
    removed_fw(&mut r);
    assert!(block_on(super::server::update(&api, &mut r, &d)).is_err());
    assert_eq!(r.remove, ["old"]);
}

#[test]
fn a_removed_id_with_no_name_known_does_not_block_the_draft() {
    let api = DeleteFails {
        rec: Recorder { answer: Some(json!({"Id": "att1"})), ..Default::default() },
        status: 404,
    };
    let d = draft();
    let mut r = block_on(save(&api, &ComposeKind::New, &d, None)).unwrap();
    // a older version: only the id, not in uploaded and not in removed
    r.remove.push("ghost".into());
    let r = block_on(save(&api, &ComposeKind::New, &d, Some(r))).unwrap();
    assert!(r.remove.is_empty());
}

#[test]
fn two_people_in_one_address_are_refused() {
    let lines = [("Bob", "b@x.com, e@y.com"), ("", "b@x.com;e@y.com")].map(|(n, a)| outlook_core::address_line(n, a));
    for line in lines {
        assert_eq!(crate::split_addresses(&line).len(), 1, "{line}");
        assert!(crate::bare_address(&line).is_none(), "{line}");
    }
}

fn on_server(id: &str, name: &str, size: u64) -> UploadedAttachment {
    UploadedAttachment { id: id.into(), name: name.into(), size, hash: None, link: Some(false) }
}

#[test]
fn a_own_file_like_a_forwarded_one_goes_up_too() {
    let (copy, own) = (with_bytes("scan.pdf", b"aaaa"), with_bytes("scan.pdf", b"bbbb"));
    let got = [on_server("s", "scan.pdf", 4)];
    let files = [copy.content_key()];
    // in both orders the copy is the one that is there
    for new in [[copy.clone(), own.clone()], [own.clone(), copy.clone()]] {
        assert_eq!(not_uploaded(&new, &got, ItemCopies::new(&[], Some(&files))), [&own]);
    }
    // the copy is not here: the own one does not hide the server file
    let d = Draft { attachments: vec![own], file_copies: Some(files.to_vec()), ..draft() };
    let r = DraftRef { uploaded: got.to_vec(), ..DraftRef::default() };
    assert_eq!(only_on_server(&d, &r), ["scan.pdf"]);
}

#[test]
fn one_local_file_hides_one_server_file() {
    let got = [on_server("a", "scan.pdf", 4), on_server("b", "scan.pdf", 4)];
    let there: Vec<&UploadedAttachment> = got.iter().collect();
    let one = LocalFile { name: "scan.pdf".into(), size: 4, key: 1, kind: CopyKind::File };
    assert_eq!(pairs(&there, std::slice::from_ref(&one)), [Some(0), None]);
    // which of the two is which does not matter
    let mut both = pairs(&there, &[one.clone(), one]);
    both.sort();
    assert_eq!(both, [Some(0), Some(1)]);
}

#[test]
fn a_empty_file_is_no_link() {
    let r = DraftRef { uploaded: vec![on_server("e", "empty.txt", 0)], ..DraftRef::default() };
    assert_eq!(only_on_server(&draft(), &r), ["empty.txt"]);
    let link = UploadedAttachment { link: Some(true), ..on_server("l", "Doc.docx", 0) };
    let r = DraftRef { uploaded: vec![link], ..DraftRef::default() };
    assert!(only_on_server(&draft(), &r).is_empty());
}

fn forward_routes(files: Value) -> crate::testkit::Routes {
    crate::testkit::Routes::new(vec![
        ("/api/beta/me/messages/old", Err(404)),
        ("/api/beta/me/messages/m1/createforward", Ok(json!({"Id": "n1"}))),
        ("/api/beta/me/messages/n1/attachments/", Ok(Value::Null)),
        ("/api/beta/me/messages/n1/attachments", Ok(json!({ "value": files }))),
        ("/api/beta/me/messages/n1", Ok(Value::Null)),
    ])
}

fn taken(name: &str, size: u64) -> LocalFile {
    LocalFile { name: name.into(), size, key: 0, kind: CopyKind::File }
}

#[test]
fn a_file_taken_off_a_forward_does_not_come_back() {
    let files = json!([{"Id": "f1", "Name": "secret.pdf", "Size": 9}, {"Id": "f2", "Name": "plan.pdf", "Size": 9}]);
    let d = Draft { taken_off: vec![taken("secret.pdf", 9)], ..draft() };
    let kind = ComposeKind::Forward("m1".into());
    let lost = DraftRef { id: "old".into(), ..DraftRef::default() };
    // the first draft, and a new one after the server lost the old
    for existing in [None, Some(lost)] {
        let api = forward_routes(files.clone());
        block_on(send(&api, &kind, &d, existing)).unwrap();
        let calls = api.calls.lock().unwrap();
        let at = |m: Method, end: &str| calls.iter().position(|c| c.method == m && c.path.ends_with(end));
        let gone = at(Method::Delete, "/attachments/f1").expect("deleted");
        assert!(gone < at(Method::Post, "/n1/send").expect("sent"));
        assert!(at(Method::Delete, "/attachments/f2").is_none());
    }
}

#[test]
fn a_forward_is_not_sent_when_the_removed_file_is_not_sure() {
    // two with that name and only one taken off, the other one is not here
    let files = json!([{"Id": "f1", "Name": "scan.pdf", "Size": 9}, {"Id": "f2", "Name": "scan.pdf", "Size": 9}]);
    let d = Draft { taken_off: vec![taken("scan.pdf", 9)], ..draft() };
    let api = forward_routes(files);
    let e = block_on(send(&api, &ComposeKind::Forward("m1".into()), &d, None)).unwrap_err();
    assert!(e.to_string().contains("scan.pdf"), "{e:#}");
    assert!(!api.paths().iter().any(|p| p.ends_with("/send")));
    // the half draft is thrown away
    assert!(api.paths().iter().any(|p| p.ends_with("/n1/move")));
}

#[test]
fn two_removed_files_with_one_name_and_size_both_go() {
    let files = json!([{"Id": "f1", "Name": "scan.pdf", "Size": 9}, {"Id": "f2", "Name": "scan.pdf", "Size": 9}]);
    let d = Draft { taken_off: vec![taken("scan.pdf", 9), taken("scan.pdf", 9)], ..draft() };
    let api = forward_routes(files);
    block_on(send(&api, &ComposeKind::Forward("m1".into()), &d, None)).unwrap();
    let gone = api.calls.lock().unwrap().iter().filter(|c| c.method == Method::Delete).count();
    assert_eq!(gone, 2);
}

#[test]
fn a_kept_file_of_a_other_size_does_not_count() {
    let files = json!([{"Id": "f1", "Name": "scan.pdf", "Size": 9}, {"Id": "f2", "Name": "scan.pdf", "Size": 9},
        {"Id": "f3", "Name": "scan.pdf", "Size": 4}]);
    let small = with_bytes("scan.pdf", b"aaaa");
    let d = Draft {
        file_copies: Some(vec![small.content_key()]),
        attachments: vec![small],
        taken_off: vec![taken("scan.pdf", 9)],
        ..draft()
    };
    let api = forward_routes(files);
    // the second big one is not here, deleting both would lose it
    assert!(block_on(send(&api, &ComposeKind::Forward("m1".into()), &d, None)).is_err());
    assert!(!api.calls.lock().unwrap().iter().any(|c| c.method == Method::Delete && c.path.contains("/attachments/")));
}

#[test]
fn a_removed_file_without_id_stays_in_the_list() {
    let api = Recorder { answer: Some(json!({"Id": "x"})), ..Default::default() };
    let mine = |name: &str| UploadedAttachment { hash: Some(5), ..on_server("", name, 9) };
    let mut r = DraftRef {
        id: "d1".into(),
        uploaded: vec![mine("b.zip")],
        remove: vec![String::new()],
        removed: vec![mine("a.zip")],
        ..DraftRef::default()
    };
    block_on(update(&api, &mut r, &draft())).unwrap();
    assert!(!api.calls.lock().unwrap().iter().any(|c| c.method == Method::Delete));
    let names: Vec<&str> = r.uploaded.iter().map(|u| u.name.as_str()).collect();
    assert_eq!(names, ["b.zip", "a.zip"]);
    assert!(r.remove.is_empty() && r.removed.is_empty());
}

#[test]
fn a_big_file_gets_its_id_from_the_draft() {
    let api = crate::testkit::Routes::new(vec![
        ("/api/beta/me/messages/d1/attachments/createUploadSession", Ok(json!({"UploadUrl": "https://outlook.office.com/api/up/1"}))),
        ("https://outlook.office.com/api/up/1", Ok(Value::Null)),
        ("/api/beta/me/messages/d1/attachments", Ok(json!({"value": [{"Id": "big1", "Name": "big.bin", "Size": 4_500_100}]}))),
        ("/api/beta/me/messages/d1", Ok(Value::Null)),
    ]);
    let d = Draft { attachments: vec![file("big.bin", 4_500_000)], ..draft() };
    let mut r = DraftRef { id: "d1".into(), ..DraftRef::default() };
    block_on(update(&api, &mut r, &d)).unwrap();
    assert_eq!(r.uploaded[0].id, "big1");
}

#[test]
fn a_content_id_counts_only_whole() {
    let body = r#"<img src="cid:logo10"><td style="background:url(cid:bg)"><img SRC='cid:a%40b'>"#;
    assert!(text_has_cid(body, "logo10") && !text_has_cid(body, "logo1"));
    assert!(text_has_cid(body, "bg") && text_has_cid(body, "a@b"));
    assert_eq!(img_cid(body, "a@b").as_deref(), Some("a%40b"));
    assert_eq!(img_cid(body, "bg"), None);
    assert_eq!(img_cid(body, "logo1"), None);
    assert_eq!(img_cid("<img src = \"cid:logo\">", "logo").as_deref(), Some("logo"));
}

#[test]
fn a_inline_file_the_quote_does_not_show_is_listed_on_a_forward() {
    let list = crate::attachments::parse_attachment_list(&json!({"value": [
        {"Id": "p1", "Name": "logo.png", "Size": 3, "IsInline": true, "ContentId": "c1"},
        {"Id": "p2", "Name": "photo.png", "Size": 3, "IsInline": true, "ContentId": "c12"},
    ]}));
    let got = super::server::copies_of(list, r#"<img src="cid:c12">"#);
    assert_eq!(got.iter().map(|u| u.id.as_str()).collect::<Vec<_>>(), ["p1"]);
}

#[test]
fn only_the_drafts_the_server_still_has_stay_on_the_list() {
    let api = crate::testkit::Routes::new(vec![
        ("/api/beta/me/messages/ok", Ok(Value::Null)),
        ("/api/beta/me/messages/gone", Err(404)),
        ("/api/beta/me/messages/busy", Err(500)),
    ]);
    let ids = ["ok", "gone", "busy"].map(str::to_owned).to_vec();
    assert_eq!(block_on(crate::discard_all(&api, ids)), ["busy"]);
    assert!(api.calls.lock().unwrap().iter().all(|c| c.method == Method::Delete), "for good, no move");
}

#[test]
fn a_draft_whose_files_can_not_be_listed_does_not_open_without_them() {
    let api = crate::testkit::Routes::new(vec![
        ("/api/beta/me/messages/d1/attachments", Err(500)),
        ("/api/beta/me/messages/d1", Ok(json!({"Id": "d1", "Subject": "x"}))),
    ]);
    assert!(block_on(load_draft(&api, "d1")).is_err());
}

#[test]
fn a_draft_with_a_new_id_remembers_the_mail_it_came_from() {
    let api = crate::testkit::Routes::new(vec![
        ("/api/beta/me/messages/new/attachments", Ok(json!({"value": []}))),
        ("/api/beta/me/messages/old", Ok(json!({"Id": "new", "Subject": "x"}))),
    ]);
    let (_, r) = block_on(load_draft(&api, "old")).unwrap();
    assert_eq!((r.id.as_str(), r.opened_from.as_deref()), ("new", Some("old")));
    // both go when it is thrown away, the new id is not known after a restart
    assert_eq!(r.ids(), ["old", "new"]);
    let saved = crate::DraftRef { id: "new".into(), ..Default::default() };
    assert_eq!(saved.ids(), ["new"]);
}

/// A personal account: a rest call is refused, owa answers with `code`.
struct Personal {
    code: &'static str,
    calls: std::sync::Mutex<Vec<FetchRequest>>,
}

impl MailApi for Personal {
    async fn get_json(&self, _path: &str) -> Result<Value> {
        anyhow::bail!("not asked")
    }

    async fn request(&self, req: FetchRequest) -> Result<Option<Value>> {
        anyhow::bail!("{} gave http 403: ErrorAccessDenied", req.path)
    }

    fn personal(&self) -> bool {
        true
    }

    async fn fetch_status(&self, req: FetchRequest) -> Result<(u16, String)> {
        self.calls.lock().unwrap().push(req);
        let class = if self.code == "NoError" { "Success" } else { "Error" };
        let v = json!({"Body": {"ResponseMessages": {"Items": [{"ResponseClass": class, "ResponseCode": self.code}]}}});
        Ok((200, v.to_string()))
    }
}

/// The owa service of a personal account is not there: a plain 404 on everything
struct NoService;

impl MailApi for NoService {
    async fn get_json(&self, _path: &str) -> Result<Value> {
        anyhow::bail!("not asked")
    }

    async fn request(&self, _req: FetchRequest) -> Result<Option<Value>> {
        anyhow::bail!("not asked")
    }

    fn personal(&self) -> bool {
        true
    }

    async fn fetch_status(&self, _req: FetchRequest) -> Result<(u16, String)> {
        Ok((404, "<html>not found</html>".into()))
    }
}

/// With the real texts of owa_calls, for both kinds of delete (the normal one is a MoveItem)
#[test]
fn only_a_mail_that_is_gone_counts_as_deleted_on_a_personal_account() {
    for permanent in [true, false] {
        let gone = Personal { code: "ErrorItemNotFound", calls: Default::default() };
        let e = block_on(crate::actions::delete(&gone, "a", permanent)).unwrap_err();
        assert!(crate::delete_found_nothing(&e), "{e:#}");
        let busy = Personal { code: "ErrorServerBusy", calls: Default::default() };
        let e = block_on(crate::actions::delete(&busy, "a", permanent)).unwrap_err();
        assert!(!crate::delete_found_nothing(&e), "{e:#}");
        let e = block_on(crate::actions::delete(&NoService, "a", permanent)).unwrap_err();
        assert!(!crate::delete_found_nothing(&e), "{e:#}");
    }
    assert!(block_on(crate::discard_for_good(&NoService, "a")).is_err());
}

#[test]
fn a_built_mail_of_a_personal_account_goes_over_owa() {
    use base64::Engine as _;
    let api = Personal { code: "NoError", calls: Default::default() };
    let mime = b"To: a@b.c\r\n\r\nsecret";
    block_on(send_mime(&api, mime)).unwrap();
    let calls = api.calls.lock().unwrap();
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].path, session::owa_path("CreateItem"));
    let body = &calls[0].body.as_ref().unwrap()["Body"];
    assert_eq!(body["MessageDisposition"], "SendAndSaveCopy");
    assert_eq!(body["SavedItemFolderId"]["BaseFolderId"]["Id"], "sentitems");
    let sent = body["Items"][0]["MimeContent"]["Value"].as_str().unwrap();
    assert_eq!(base64::engine::general_purpose::STANDARD.decode(sent).unwrap(), mime);
}

#[test]
fn a_built_mail_that_owa_refuses_is_a_error() {
    let api = Personal { code: "ErrorInvalidRecipients", calls: Default::default() };
    let e = block_on(send_mime(&api, b"x")).unwrap_err();
    assert!(format!("{e:#}").contains("ErrorInvalidRecipients"));
}

/// The draft with id `old` is not known any more (an imap account after a restart).
struct LostDraft {
    rec: Recorder,
    delete_works: bool,
}

impl MailApi for LostDraft {
    async fn get_json(&self, path: &str) -> Result<Value> {
        self.rec.get_json(path).await
    }

    async fn request(&self, req: FetchRequest) -> Result<Option<Value>> {
        let path = req.path.clone();
        let delete = req.method == Method::Delete;
        let answer = self.rec.request(req).await;
        if delete && self.delete_works {
            return Ok(None);
        }
        if path.contains("/d.1.1") {
            anyhow::bail!("{path} gave http 404: {{\"error\":{{\"code\":\"imap\"}}}}");
        }
        answer
    }
}

#[test]
fn a_lost_draft_is_made_again_and_its_old_copy_goes() {
    for delete_works in [true, false] {
        let api = LostDraft {
            rec: Recorder { answer: Some(json!({"Id": "d.2.1"})), ..Default::default() },
            delete_works,
        };
        let old = DraftRef { id: "d.1.1".into(), ..Default::default() };
        let mut d = draft();
        d.attachments.clear();
        let r = block_on(save(&api, &ComposeKind::New, &d, Some(old))).unwrap();
        assert_eq!(r.id, "d.2.1");
        let calls = api.rec.calls.lock().unwrap();
        // last of all: the new one has to be there before the old one goes
        let last = calls.last().unwrap();
        assert!(last.method == Method::Delete && last.path.ends_with("/d.1.1"), "{}", last.path);
    }
}

#[test]
fn the_files_are_in_the_new_copy_before_the_old_one_goes() {
    let api = LostDraft {
        rec: Recorder { answer: Some(json!({"Id": "d.2.1"})), ..Default::default() },
        delete_works: true,
    };
    let old = DraftRef { id: "d.1.1".into(), ..Default::default() };
    let d = Draft { attachments: vec![file("a.txt", 2)], ..draft() };
    block_on(save(&api, &ComposeKind::New, &d, Some(old))).unwrap();
    let calls = api.rec.calls.lock().unwrap();
    let last = |want: &dyn Fn(&FetchRequest) -> bool| calls.iter().rposition(want).unwrap();
    let file = last(&|c| c.path.contains("/d.2.1/attachments"));
    let written = last(&|c| c.method == Method::Patch && c.path.ends_with("/d.2.1"));
    let gone = last(&|c| c.method == Method::Delete && c.path.ends_with("/d.1.1"));
    assert!(file < written && written < gone, "{file} {written} {gone}");
}
