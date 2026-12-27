// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! A fake pop3 server on a local socket, plain tcp (the tls part is the same as imap).

use std::sync::{Arc, Mutex};

use tokio::io::{AsyncBufReadExt as _, AsyncWriteExt as _, BufReader};
use tokio::net::{TcpListener, TcpStream};

use super::client::Client;
use super::fetch::{Leave, round, should_remove};
use super::local::{ALREADY_THERE, Known, Local};

#[derive(Default)]
struct Server {
    /// (uidl, mail, size LIST says) of the mails on the server
    mails: Vec<(String, Vec<u8>, Option<u64>)>,
    /// every command it got
    log: Vec<String>,
    /// an answer in place of the normal one for this command
    broken: Option<(&'static str, Vec<u8>)>,
}

type Shared = Arc<Mutex<Server>>;

fn mail(subject: &str, body: &str) -> Vec<u8> {
    format!("From: a@x.org\r\nTo: me@y.org\r\nSubject: {subject}\r\n\r\n{body}\r\n").into_bytes()
}

fn server(mails: &[(&str, Vec<u8>)]) -> Shared {
    Arc::new(Mutex::new(Server {
        mails: mails.iter().map(|(u, m)| ((*u).to_owned(), m.clone(), None)).collect(),
        ..Default::default()
    }))
}

/// one session: commands until QUIT, the DELE ones go at QUIT only
async fn session(s: Shared, stream: TcpStream) {
    let mut io = BufReader::new(stream);
    let _ = io.get_mut().write_all(b"+OK fake pop3 ready\r\n").await;
    let mut dele: Vec<usize> = Vec::new();
    loop {
        let mut line = String::new();
        if io.read_line(&mut line).await.unwrap_or(0) == 0 {
            return;
        }
        let cmd = line.trim_end().to_owned();
        let verb = cmd.split(' ').next().unwrap_or("").to_ascii_uppercase();
        let (out, quit) = {
            let mut st = s.lock().unwrap();
            st.log.push(cmd.clone());
            if let Some((v, ans)) = &st.broken
                && *v == verb
            {
                (ans.clone(), false)
            } else {
                let arg = cmd.split(' ').nth(1).and_then(|n| n.parse::<usize>().ok());
                let live: Vec<usize> = (0..st.mails.len()).filter(|i| !dele.contains(i)).collect();
                let mut o = Vec::new();
                let mut quit = false;
                match verb.as_str() {
                    "USER" => o.extend_from_slice(b"+OK\r\n"),
                    "PASS" if cmd == "PASS right" => o.extend_from_slice(b"+OK logged in\r\n"),
                    "PASS" => o.extend_from_slice(b"-ERR [AUTH] wrong\r\n"),
                    "STLS" => o.extend_from_slice(b"-ERR no tls here\r\n"),
                    "STAT" => {
                        let size: usize = live.iter().map(|i| st.mails[*i].1.len()).sum();
                        o.extend_from_slice(format!("+OK {} {size}\r\n", live.len()).as_bytes());
                    }
                    "UIDL" => {
                        o.extend_from_slice(b"+OK\r\n");
                        for i in &live {
                            o.extend_from_slice(format!("{} {}\r\n", i + 1, st.mails[*i].0).as_bytes());
                        }
                        o.extend_from_slice(b".\r\n");
                    }
                    "LIST" => {
                        o.extend_from_slice(b"+OK\r\n");
                        for i in &live {
                            let (_, m, size) = &st.mails[*i];
                            let size = size.unwrap_or(m.len() as u64);
                            o.extend_from_slice(format!("{} {size}\r\n", i + 1).as_bytes());
                        }
                        o.extend_from_slice(b".\r\n");
                    }
                    "RETR" => match arg.filter(|n| *n >= 1 && live.contains(&(n - 1))) {
                        Some(n) => {
                            o.extend_from_slice(b"+OK\r\n");
                            for l in st.mails[n - 1].1.split_inclusive(|b| *b == b'\n') {
                                if l.starts_with(b".") {
                                    o.push(b'.');
                                }
                                o.extend_from_slice(l);
                            }
                            o.extend_from_slice(b".\r\n");
                        }
                        None => o.extend_from_slice(b"-ERR no such message\r\n"),
                    },
                    "DELE" => match arg.filter(|n| *n >= 1 && live.contains(&(n - 1))) {
                        Some(n) => {
                            dele.push(n - 1);
                            o.extend_from_slice(b"+OK marked\r\n");
                        }
                        None => o.extend_from_slice(b"-ERR no such message\r\n"),
                    },
                    "QUIT" => {
                        let keep: Vec<_> = st
                            .mails
                            .drain(..)
                            .enumerate()
                            .filter(|(i, _)| !dele.contains(i))
                            .map(|(_, m)| m)
                            .collect();
                        st.mails = keep;
                        o.extend_from_slice(b"+OK bye\r\n");
                        quit = true;
                    }
                    _ => o.extend_from_slice(b"-ERR unknown\r\n"),
                }
                (o, quit)
            }
        };
        if io.get_mut().write_all(&out).await.is_err() || quit {
            return;
        }
    }
}

async fn listen(s: Shared) -> std::net::SocketAddr {
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = l.local_addr().unwrap();
    tokio::spawn(async move {
        while let Ok((c, _)) = l.accept().await {
            tokio::spawn(session(s.clone(), c));
        }
    });
    addr
}

async fn login(addr: std::net::SocketAddr) -> Client<TcpStream> {
    let mut c = Client::greet(TcpStream::connect(addr).await.unwrap()).await.unwrap();
    c.login("me", "right").await.unwrap();
    c
}

fn rt() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap()
}

const T0: i64 = 1_800_000_000;
const DAY: i64 = 86_400;

#[test]
fn each_mail_is_fetched_once_and_kept() {
    rt().block_on(async {
        let s = server(&[("u1", mail("one", "hi")), ("u2", mail("two", ".dot line\r\n..two"))]);
        let addr = listen(s.clone()).await;
        let mut local = Local::in_memory().unwrap();
        let leave = Leave::default();
        let r = round(&mut login(addr).await, &mut local, &leave, T0).await.unwrap();
        assert_eq!((r.fetched, r.removed), (2, 0));
        let r = round(&mut login(addr).await, &mut local, &leave, T0 + 60).await.unwrap();
        assert_eq!((r.fetched, r.removed), (0, 0));
        assert_eq!(local.counts("inbox").unwrap(), (2, 2));
        assert_eq!(s.lock().unwrap().mails.len(), 2);
        assert_eq!(s.lock().unwrap().log.iter().filter(|c| c.starts_with("RETR")).count(), 2);
        // dot-stuffing undone, the mail is the same as on the server
        let id = local.list("inbox", 10, 0).unwrap().into_iter().find(|r| r.head.windows(12).any(|w| w == b"Subject: two")).unwrap().id;
        let raw = local.raw(id).unwrap().unwrap();
        assert_eq!(raw, mail("two", ".dot line\r\n..two"));
    });
}

/// (subject is in the head, time it came in) of every mail of the inbox
fn came_in(local: &Local, subject: &str) -> i64 {
    let want = format!("Subject: {subject}\r\n").into_bytes();
    let rows = local.list("inbox", 500, 0).unwrap();
    rows.iter().find(|r| r.head.windows(want.len()).any(|w| w == want)).unwrap().arrived
}

#[test]
fn only_mail_after_the_first_fetch_is_new() {
    rt().block_on(async {
        // more than one round of old mail
        let old: Vec<(String, Vec<u8>)> =
            (0..super::fetch::MAX_PER_ROUND + 5).map(|i| (format!("u{i}"), mail(&format!("old{i}"), "a"))).collect();
        let list: Vec<(&str, Vec<u8>)> = old.iter().map(|(u, m)| (u.as_str(), m.clone())).collect();
        let s = server(&list);
        let addr = listen(s.clone()).await;
        let mut local = Local::in_memory().unwrap();
        let leave = Leave::default();
        let r = round(&mut login(addr).await, &mut local, &leave, T0).await.unwrap();
        assert!(r.more);
        // this one comes in before the old mail is all here
        s.lock().unwrap().mails.push(("m1".into(), mail("between", "x"), None));
        let r = round(&mut login(addr).await, &mut local, &leave, T0 + 60).await.unwrap();
        assert!(!r.more);
        assert_eq!(came_in(&local, "between"), T0 + 60);
        assert_eq!(came_in(&local, "old0"), ALREADY_THERE);
        assert_eq!(came_in(&local, "old104"), ALREADY_THERE);
        // this one says it is from 2001, but it came in now
        let faked = [b"Date: Mon, 1 Jan 2001 10:00:00 +0000\r\n".to_vec(), mail("faked", "x")].concat();
        s.lock().unwrap().mails.push(("n1".into(), faked, None));
        round(&mut login(addr).await, &mut local, &leave, T0 + 120).await.unwrap();
        assert_eq!(came_in(&local, "faked"), T0 + 120);
        // and it is on the first page, else the sync never sees it
        assert_eq!(local.list("inbox", 1, 0).unwrap()[0].arrived, T0 + 120);
    });
}

#[test]
fn old_mail_the_server_refused_first_is_still_old() {
    rt().block_on(async {
        let s = server(&[("u1", mail("one", "a"))]);
        let addr = listen(s.clone()).await;
        let mut local = Local::in_memory().unwrap();
        let leave = Leave::default();
        s.lock().unwrap().broken = Some(("RETR", b"-ERR busy\r\n".to_vec()));
        assert_eq!(round(&mut login(addr).await, &mut local, &leave, T0).await.unwrap().skipped, 1);
        s.lock().unwrap().broken = None;
        round(&mut login(addr).await, &mut local, &leave, T0 + 60).await.unwrap();
        assert_eq!(came_in(&local, "one"), ALREADY_THERE);
    });
}

#[test]
fn new_uidls_for_old_mail_do_not_make_it_new() {
    rt().block_on(async {
        // more than one round, so the second one knows some of the new uidls
        let n = super::fetch::MAX_PER_ROUND + 5;
        let old: Vec<(String, Vec<u8>)> = (0..n).map(|i| (format!("a{i}"), mail("old", "a"))).collect();
        let list: Vec<(&str, Vec<u8>)> = old.iter().map(|(u, m)| (u.as_str(), m.clone())).collect();
        let s = server(&list);
        let addr = listen(s.clone()).await;
        let mut local = Local::in_memory().unwrap();
        let leave = Leave::default();
        for _ in 0..2 {
            round(&mut login(addr).await, &mut local, &leave, T0).await.unwrap();
        }
        for (i, m) in s.lock().unwrap().mails.iter_mut().enumerate() {
            m.0 = format!("b{i}");
        }
        for _ in 0..2 {
            round(&mut login(addr).await, &mut local, &leave, T0 + 60).await.unwrap();
        }
        let count = |at: i64| local.list("inbox", 500, 0).unwrap().iter().filter(|r| r.arrived == at).count();
        assert_eq!((count(ALREADY_THERE), count(0)), (n, n));
    });
}

#[test]
fn not_kept_means_removed_after_it_is_here() {
    rt().block_on(async {
        let s = server(&[("u1", mail("one", "a")), ("u2", mail("two", "b"))]);
        let addr = listen(s.clone()).await;
        let mut local = Local::in_memory().unwrap();
        let leave = Leave { keep: false, ..Leave::default() };
        let r = round(&mut login(addr).await, &mut local, &leave, T0).await.unwrap();
        assert_eq!((r.fetched, r.removed), (2, 2));
        assert!(s.lock().unwrap().mails.is_empty());
        // the mails stay here, the uidls are forgotten (the server has them no more)
        assert_eq!(local.counts("inbox").unwrap(), (2, 2));
        assert!(local.uidls().unwrap().is_empty());
    });
}

#[test]
fn removed_after_n_days_or_when_deleted_here() {
    rt().block_on(async {
        let s = server(&[("u1", mail("one", "a")), ("u2", mail("two", "b"))]);
        let addr = listen(s.clone()).await;
        let mut local = Local::in_memory().unwrap();
        let days = Leave { keep: true, remove_after_days: 7, remove_when_deleted: false };
        round(&mut login(addr).await, &mut local, &days, T0).await.unwrap();
        let r = round(&mut login(addr).await, &mut local, &days, T0 + 6 * DAY).await.unwrap();
        assert_eq!(r.removed, 0);
        let r = round(&mut login(addr).await, &mut local, &days, T0 + 7 * DAY).await.unwrap();
        assert_eq!(r.removed, 2);
        assert!(s.lock().unwrap().mails.is_empty());

        let s = server(&[("u3", mail("three", "c")), ("u4", mail("four", "d"))]);
        let addr = listen(s.clone()).await;
        let deleted = Leave { keep: true, remove_after_days: 0, remove_when_deleted: true };
        round(&mut login(addr).await, &mut local, &deleted, T0).await.unwrap();
        let k = local.known("u3").unwrap().unwrap();
        // to Deleted Items is not yet deleted, only out of there
        local.move_to(k.mail.unwrap(), "deleteditems").unwrap();
        let r = round(&mut login(addr).await, &mut local, &deleted, T0 + 10).await.unwrap();
        assert_eq!(r.removed, 0);
        local.remove(k.mail.unwrap()).unwrap();
        let r = round(&mut login(addr).await, &mut local, &deleted, T0 + 20).await.unwrap();
        assert_eq!((r.fetched, r.removed), (0, 1));
        let left: Vec<String> = s.lock().unwrap().mails.iter().map(|m| m.0.clone()).collect();
        assert_eq!(left, vec!["u4".to_owned()]);
    });
}

#[test]
fn too_big_mails_stay_on_the_server_and_are_not_retried() {
    rt().block_on(async {
        let s = server(&[("big", mail("big", "x")), ("ok", mail("ok", "y"))]);
        s.lock().unwrap().mails[0].2 = Some(super::client::MAX_MAIL + 1);
        let addr = listen(s.clone()).await;
        let mut local = Local::in_memory().unwrap();
        let leave = Leave { keep: false, ..Leave::default() };
        let r = round(&mut login(addr).await, &mut local, &leave, T0).await.unwrap();
        assert_eq!((r.fetched, r.skipped, r.removed), (1, 1, 1));
        let r = round(&mut login(addr).await, &mut local, &leave, T0 + 1).await.unwrap();
        assert_eq!((r.fetched, r.skipped, r.removed), (0, 0, 0));
        assert_eq!(s.lock().unwrap().mails.len(), 1);
        assert!(!s.lock().unwrap().log.iter().any(|c| c == "RETR 1"));
    });
}

#[test]
fn bad_server_answers_are_errors_not_crashes() {
    rt().block_on(async {
        let mut local = Local::in_memory().unwrap();
        let leave = Leave { keep: false, ..Leave::default() };
        for (verb, ans) in [
            ("STAT", b"+OK lots\r\n".to_vec()),
            ("STAT", b"* what\r\n".to_vec()),
            ("UIDL", b"-ERR no uidl\r\n".to_vec()),
            ("RETR", [b"+OK\r\n".to_vec(), vec![b'a'; super::client::MAX_LINE + 10]].concat()),
        ] {
            let s = server(&[("u1", mail("one", "a"))]);
            s.lock().unwrap().broken = Some((verb, ans));
            let addr = listen(s.clone()).await;
            let r = round(&mut login(addr).await, &mut local, &leave, T0).await;
            assert!(r.is_err(), "{verb}");
            // nothing removed when the round broke off
            assert_eq!(s.lock().unwrap().mails.len(), 1, "{verb}");
            assert!(!s.lock().unwrap().log.iter().any(|c| c.starts_with("DELE")));
        }
        assert_eq!(local.counts("inbox").unwrap(), (0, 0));
    });
}

#[test]
fn odd_uidl_lines_are_skipped_and_twice_counts_once() {
    rt().block_on(async {
        let s = server(&[("u1", mail("one", "a"))]);
        s.lock().unwrap().broken = Some((
            "UIDL",
            b"+OK\r\n1 u1\r\n1 u1\r\nx nonumber\r\n0 zero\r\n2 has\x01ctl\r\n.\r\n".to_vec(),
        ));
        let addr = listen(s).await;
        let mut c = login(addr).await;
        assert_eq!(c.uidl().await.unwrap(), vec![(1, "u1".to_owned())]);
    });
}

#[test]
fn wrong_password_and_no_stls_stop_the_login() {
    rt().block_on(async {
        let s = server(&[]);
        let addr = listen(s.clone()).await;
        let mut c = Client::greet(TcpStream::connect(addr).await.unwrap()).await.unwrap();
        assert!(c.login("me", "wrong").await.is_err());
        assert!(c.login("me\r\nDELE 1", "right").await.is_err());
        let c = Client::greet(TcpStream::connect(addr).await.unwrap()).await.unwrap();
        assert!(c.stls().await.is_err());
        // after the refused STLS no USER line went out on that connection
        let log = s.lock().unwrap().log.clone();
        assert_eq!(log.last().map(String::as_str), Some("STLS"));
        assert!(!log.iter().any(|l| l.contains("DELE")));
    });
}

#[test]
fn remove_rules() {
    let k = |fetched, mail: Option<i64>, gone| Known { fetched, mail, gone };
    let keep = Leave::default();
    assert!(!should_remove(&k(0, Some(1), true), &keep, T0));
    let gone = Leave { remove_when_deleted: true, ..keep };
    assert!(should_remove(&k(0, Some(1), true), &gone, T0));
    assert!(!should_remove(&k(0, None, false), &Leave { keep: false, ..keep }, T0));
    let week = Leave { remove_after_days: 7, ..keep };
    assert!(!should_remove(&k(T0, Some(1), false), &week, T0 + 7 * DAY - 1));
    assert!(should_remove(&k(T0, Some(1), false), &week, T0 + 7 * DAY));
}

#[test]
fn a_mail_the_server_refuses_does_not_stop_the_round() {
    rt().block_on(async {
        let s = server(&[("u1", mail("one", "a")), ("u2", mail("two", "b"))]);
        s.lock().unwrap().broken = Some(("RETR", b"-ERR busy, try later\r\n".to_vec()));
        let addr = listen(s.clone()).await;
        let mut local = Local::in_memory().unwrap();
        let leave = Leave::default();
        let r = round(&mut login(addr).await, &mut local, &leave, T0).await.unwrap();
        assert_eq!((r.fetched, r.skipped), (0, 2), "both refused, the round still ends");
        s.lock().unwrap().broken = None;
        let r = round(&mut login(addr).await, &mut local, &leave, T0 + 60).await.unwrap();
        assert_eq!(r.fetched, 2, "the next round gets them");
    });
}

#[test]
fn one_empty_answer_does_not_fetch_everything_again() {
    rt().block_on(async {
        let s = server(&[("u1", mail("one", "a"))]);
        let addr = listen(s.clone()).await;
        let mut local = Local::in_memory().unwrap();
        let leave = Leave::default();
        assert_eq!(round(&mut login(addr).await, &mut local, &leave, T0).await.unwrap().fetched, 1);
        // the server says once it has nothing
        s.lock().unwrap().broken = Some(("STAT", b"+OK 0 0\r\n".to_vec()));
        round(&mut login(addr).await, &mut local, &leave, T0 + 60).await.unwrap();
        s.lock().unwrap().broken = None;
        let r = round(&mut login(addr).await, &mut local, &leave, T0 + 120).await.unwrap();
        assert_eq!(r.fetched, 0, "the kept mail is not downloaded a second time");
    });
}

/// A compose that throws its draft away (a move) and one where Encrypt went on (a delete):
/// both know only the id of the draft here, not the one of the mail in Drafts.
#[test]
fn a_draft_goes_out_of_drafts_by_its_own_id() {
    use crate::route::Op;
    rt().block_on(async {
        let mut pop = super::Pop {
            account: crate::conn::Account {
                address: "me@example.com".into(),
                name: "Me".into(),
                imap_host: "pop.example.com".into(),
                imap_port: 995,
                smtp_host: "smtp.example.com".into(),
                smtp_port: 465,
                username: "me@example.com".into(),
            },
            auth: crate::auth::Auth::Password("x".into()),
            leave: Leave::default(),
            local: Local::in_memory().unwrap(),
            events: None,
            last_fetch: None,
            failing: false,
        };
        let mut drafts = crate::draft::Drafts::default();
        for erase in [true, false] {
            let made = crate::answer(&mut pop, &mut drafts, Op::NewDraft).await.unwrap().unwrap();
            let id = made["Id"].as_str().unwrap().to_owned();
            let text = serde_json::json!({"Subject": "secret"});
            crate::answer(&mut pop, &mut drafts, Op::Patch(id.clone(), text)).await.unwrap();
            assert_eq!(pop.local.counts("drafts").unwrap().1, 1);
            let op = if erase { Op::Delete(id.clone()) } else { Op::Move(id.clone(), "deleteditems".into()) };
            crate::answer(&mut pop, &mut drafts, op).await.unwrap();
            assert_eq!(pop.local.counts("drafts").unwrap().1, 0, "erase: {erase}");
            assert!(drafts.draft(&id).is_none());
        }
        // after a restart nothing is known of an older draft: that is a 404, then the mail
        // code makes a new one. And its copy in Drafts can still go
        let made = crate::answer(&mut pop, &mut drafts, Op::NewDraft).await.unwrap().unwrap();
        let id = made["Id"].as_str().unwrap().to_owned();
        let text = serde_json::json!({"Subject": "kept at quit"});
        crate::answer(&mut pop, &mut drafts, Op::Patch(id.clone(), text.clone())).await.unwrap();
        let mut fresh = crate::draft::Drafts::default();
        for op in [Op::Patch(id.clone(), text), Op::Message(id.clone()), Op::Send(id.clone())] {
            let e = crate::answer(&mut pop, &mut fresh, op).await.unwrap_err();
            assert_eq!(crate::refusal::status_of(&e), 404, "{e:#}");
        }
        crate::answer(&mut pop, &mut fresh, Op::Delete(id)).await.unwrap();
        assert_eq!(pop.local.counts("drafts").unwrap().1, 0);
        // a delete or move that is sent again, the mail is gone already
        let id = pop.local.add_fetched("u1", &mail("once", "x"), 1_800_000_000).unwrap();
        let uid = u32::try_from(id).unwrap();
        let id = crate::ids::message_id(&crate::ids::MsgRef { mailbox: super::ID_BOX.into(), validity: 1, uid });
        for op in [Op::Delete(id.clone()), Op::Delete(id.clone()), Op::Move(id, "deleteditems".into())] {
            crate::answer(&mut pop, &mut fresh, op).await.unwrap();
        }
        assert_eq!(pop.local.counts("inbox").unwrap().1, 0);
    });
}
