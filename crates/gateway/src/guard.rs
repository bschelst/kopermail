// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! What kopermail may ask the browser. Only the devtools methods the session uses go
//! through, navigation only to outlook and microsoft sign-in pages, downloads only off.
//! On a desktop the gateway turns the downloads off itself first (downloads.rs).
//! Without this a stolen gateway password gives the whole browser: any site, file://
//! pages of the vm, downloads on its disk.
//!
//! Be honest about the limit: Runtime.evaluate and the cookie methods stay, the session
//! needs them. So a stolen gateway password still means the mail session of that user
//! (its cookies). A page script can also open an other address and read it, one in the
//! network of the gateway or on the machine itself too. That is not blocked: a company
//! sign-in page (ADFS) is often on such an address. So who has a gateway password can reach
//! what the gateway reaches: put it where that is fine. The guard keeps files, downloads and
//! the rest of devtools closed, the password and the lockout keep the session closed.

use serde::Deserialize;
use serde_json::json;

/// Every method the kopermail session sends (crates/session: browser, page, park), plus
/// the few that rusty-teams needs on top (`FOR_TEAMS`). A new one there must be added
/// here too, else it gets a clear error back.
const ALLOWED: &[&str] = &[
    "Browser.close",
    "Browser.getVersion",
    "Browser.getWindowBounds",
    "Browser.getWindowForTarget",
    "Browser.setDownloadBehavior",
    "Browser.setWindowBounds",
    "Network.enable",
    // the cookies of a android WebView, it has no Storage domain (same power)
    "Network.getAllCookies",
    "Network.setCookies",
    "Network.setUserAgentOverride",
    // reads the notification stream of outlook, no more power then Runtime.evaluate
    "Network.streamResourceContent",
    // the sign-in bar (sign_in_mark.rs), no more power then Runtime.evaluate
    "Page.addScriptToEvaluateOnNewDocument",
    // rusty-teams turns events off again, that takes power away only
    "Page.disable",
    "Page.enable",
    "Page.navigate",
    "Page.reload",
    // downloads off in a android WebView, Browser.setDownloadBehavior is not there
    "Page.setDownloadBehavior",
    // park.rs wakes a frozen page again (frozen -> active), it gives no extra power
    "Page.setWebLifecycleState",
    // rusty-teams: removes its page script again
    "Page.removeScriptToEvaluateOnNewDocument",
    // rusty-teams: its page script calls back through a binding, no more power then
    // Runtime.evaluate
    "Runtime.addBinding",
    "Runtime.disable",
    "Runtime.enable",
    "Runtime.evaluate",
    "Storage.getCookies",
    "Storage.setCookies",
    "Target.attachToTarget",
    "Target.getTargets",
    "Target.setAutoAttach",
    "Target.setDiscoverTargets",
];

/// Sent by rusty-teams but not by kopermail itself. The page script of teams calls back
/// through a binding; it navigates only to teams.cloud.microsoft, that is a
/// .cloud.microsoft host and passes valid_start already.
#[cfg(test)]
const FOR_TEAMS: &[&str] = &[
    "Page.disable",
    "Page.removeScriptToEvaluateOnNewDocument",
    "Runtime.addBinding",
    "Runtime.disable",
    "Runtime.enable",
];

/// Only the fields that are checked; serde skips the rest, so a big
/// Runtime.evaluate (a mail with attachments) is not copied once more.
#[derive(Deserialize, Default)]
struct Params {
    url: Option<String>,
    behavior: Option<String>,
}

/// A duplicate key is a parse error here: no {"method":"a","method":"b"} tricks where
/// the browser would maybe take the other one.
#[derive(Deserialize)]
struct Command {
    id: Option<u64>,
    method: Option<String>,
    #[serde(rename = "sessionId")]
    session_id: Option<String>,
    params: Option<Params>,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Action {
    Forward,
    /// not for the browser: this error answer goes back to kopermail
    Refuse {
        answer: Vec<u8>,
        reason: String,
    },
    /// not a devtools command at all: end the connection
    Close(String),
}

/// Why this command may not go to the browser, None when it may.
fn refusal(method: &str, params: &Params) -> Option<String> {
    if !ALLOWED.contains(&method) {
        return Some(format!("{method} is not allowed through the gateway"));
    }
    match method {
        "Page.navigate" => match params.url.as_deref() {
            Some(url) if session::remote::proto::valid_start(url) => None,
            _ => Some("Page.navigate only to outlook and microsoft sign-in pages".into()),
        },
        "Browser.setDownloadBehavior" | "Page.setDownloadBehavior" => {
            match params.behavior.as_deref() {
                Some("deny") => None,
                _ => Some("downloads stay off on the gateway".into()),
            }
        }
        _ => None,
    }
}

/// What kopermail gets on every command while the phone paused the traffic.
pub const PAUSED: &str = "the traffic is paused on the phone, resume it in the gateway app";

/// One message from kopermail, without its NUL.
pub fn check(msg: &[u8]) -> Action {
    check_with(msg, false)
}

/// The same, but with `paused` every command gets a error answer at once: nothing goes
/// to the browser and the connection stays. A garbage message still closes it.
pub fn check_with(msg: &[u8], paused: bool) -> Action {
    let cmd: Command = match serde_json::from_slice(msg) {
        Ok(c) => c,
        Err(e) => return Action::Close(format!("not a devtools command: {e}")),
    };
    let (Some(id), Some(method)) = (cmd.id, cmd.method) else {
        return Action::Close("a devtools command without id or method".into());
    };
    let params = cmd.params.unwrap_or_default();
    let reason = if paused {
        Some(PAUSED.to_owned())
    } else {
        refusal(&method, &params)
    };
    let Some(reason) = reason else {
        return Action::Forward;
    };
    let mut answer = json!({
        "id": id,
        "error": { "code": -32601, "message": format!("kopermail-gateway: {reason}") },
    });
    if let Some(s) = cmd.session_id {
        answer["sessionId"] = json!(s);
    }
    let mut answer = answer.to_string().into_bytes();
    answer.push(0);
    Action::Refuse { answer, reason }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn refused(msg: &str) -> String {
        match check(msg.as_bytes()) {
            Action::Refuse { answer, reason } => {
                assert_eq!(answer.last(), Some(&0));
                let v: serde_json::Value =
                    serde_json::from_slice(&answer[..answer.len() - 1]).unwrap();
                assert_eq!(v["error"]["code"], -32601);
                reason
            }
            other => panic!("not refused: {other:?}"),
        }
    }

    #[test]
    fn the_session_commands_go_through() {
        for msg in [
            r#"{"id":1,"method":"Target.getTargets","params":{}}"#,
            r#"{"id":2,"method":"Runtime.evaluate","sessionId":"S","params":{"expression":"fetch('/x')","awaitPromise":true}}"#,
            r#"{"id":3,"method":"Page.navigate","sessionId":"S","params":{"url":"https://outlook.office.com/mail/"}}"#,
            r#"{"id":4,"method":"Page.navigate","params":{"url":"https://outlook.cloud.microsoft.mcas.ms/mail/"}}"#,
            r#"{"id":5,"method":"Browser.setDownloadBehavior","params":{"behavior":"deny"}}"#,
            r#"{"id":6,"method":"Browser.close"}"#,
            r#"{"id":7,"method":"Page.addScriptToEvaluateOnNewDocument","sessionId":"S","params":{"source":"1"}}"#,
        ] {
            assert_eq!(check(msg.as_bytes()), Action::Forward, "{msg}");
        }
    }

    #[test]
    fn other_methods_get_an_error_with_the_same_id() {
        let msg = r#"{"id":7,"method":"Target.createTarget","sessionId":"S","params":{"url":"https://evil.example/"}}"#;
        let Action::Refuse { answer, .. } = check(msg.as_bytes()) else {
            panic!("not refused");
        };
        let v: serde_json::Value = serde_json::from_slice(&answer[..answer.len() - 1]).unwrap();
        assert_eq!(v["id"], 7);
        assert_eq!(v["sessionId"], "S");
        assert!(
            refused(r#"{"id":8,"method":"Page.printToPDF","params":{}}"#).contains("not allowed")
        );
        // the android one may only turn downloads off, like the browser one
        assert!(
            refused(
                r#"{"id":9,"method":"Page.setDownloadBehavior","params":{"behavior":"allow"}}"#
            )
            .contains("downloads stay off")
        );
        let deny = r#"{"id":10,"method":"Page.setDownloadBehavior","sessionId":"S","params":{"behavior":"deny"}}"#;
        assert!(matches!(check(deny.as_bytes()), Action::Forward));
    }

    #[test]
    fn paused_every_command_gets_a_answer_and_garbage_still_closes() {
        let msg =
            r#"{"id":11,"method":"Runtime.evaluate","sessionId":"S","params":{"expression":"1"}}"#;
        assert_eq!(check_with(msg.as_bytes(), false), Action::Forward);
        let Action::Refuse { answer, reason } = check_with(msg.as_bytes(), true) else {
            panic!("not refused while paused");
        };
        assert_eq!(reason, PAUSED);
        let v: serde_json::Value = serde_json::from_slice(&answer[..answer.len() - 1]).unwrap();
        assert_eq!(v["id"], 11);
        assert_eq!(v["sessionId"], "S");
        assert!(matches!(check_with(b"garbage", true), Action::Close(_)));
    }

    #[test]
    fn navigation_and_downloads_are_held_in() {
        for url in [
            "file:///C:/Users/bart/Documents/",
            "https://evil.example/",
            "http://outlook.office.com/mail/",
            "chrome://settings",
        ] {
            let msg = format!(r#"{{"id":9,"method":"Page.navigate","params":{{"url":"{url}"}}}}"#);
            assert!(refused(&msg).contains("Page.navigate"), "{url}");
        }
        assert!(
            refused(r#"{"id":10,"method":"Page.navigate","params":{}}"#).contains("Page.navigate")
        );
        let allow = r#"{"id":11,"method":"Browser.setDownloadBehavior","params":{"behavior":"allow","downloadPath":"C:\\x"}}"#;
        assert!(refused(allow).contains("downloads"));
    }

    /// Every "Domain.method" in the session code that runs over the gateway is on the
    /// list, and the list has nothing the session does not use. Events are no commands.
    #[test]
    fn the_list_is_what_the_session_sends() {
        const SESSION: &[&str] = &[
            include_str!("../../session/src/browser.rs"),
            include_str!("../../session/src/browser/events.rs"),
            include_str!("../../session/src/browser/fetching.rs"),
            include_str!("../../session/src/browser/login_step.rs"),
            include_str!("../../session/src/browser/start.rs"),
            include_str!("../../session/src/page.rs"),
            include_str!("../../session/src/park.rs"),
            include_str!("../../session/src/park/clock.rs"),
            include_str!("../../session/src/park/pages.rs"),
            include_str!("../../session/src/sign_in_mark.rs"),
            include_str!("../../session/src/tokens.rs"),
            include_str!("../../session/src/cdp.rs"),
        ];
        const EVENTS: &[&str] = &[
            "Network.requestWillBeSent",
            "Page.frameNavigated",
            "Target.attachedToTarget",
            "Target.targetCreated",
            "Target.targetDestroyed",
            "Target.detachedFromTarget",
            "Target.targetInfoChanged",
        ];
        const DOMAINS: &[&str] = &[
            "Browser.",
            "Network.",
            "Page.",
            "Runtime.",
            "Storage.",
            "Target.",
            "Fetch.",
            "Emulation.",
            "DOM.",
            "Input.",
        ];
        let mut used = std::collections::BTreeSet::new();
        // each "Domain. up to the closing quote, no guessing about which quotes pair up
        for src in SESSION {
            for d in DOMAINS {
                let open = format!("\"{d}");
                for (at, _) in src.match_indices(&open) {
                    let rest = src.get(at + 1..).unwrap_or_default();
                    let Some(end) = rest.find('"') else { continue };
                    let name = rest.get(..end).unwrap_or_default();
                    let plain = name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'.');
                    if plain && name.len() > d.len() && !EVENTS.contains(&name) {
                        used.insert(name);
                    }
                }
            }
        }
        for m in &used {
            assert!(
                ALLOWED.contains(m),
                "{m} is sent by the session but not allowed in guard.rs"
            );
        }
        for m in ALLOWED {
            assert!(
                used.contains(m) || FOR_TEAMS.contains(m),
                "{m} is allowed but the session does not send it"
            );
        }
    }

    #[test]
    fn teams_gets_through() {
        for msg in [
            r#"{"id":20,"method":"Runtime.enable","sessionId":"S1"}"#,
            r#"{"id":25,"method":"Runtime.disable","sessionId":"S1"}"#,
            r#"{"id":26,"method":"Page.disable","sessionId":"S1"}"#,
            r#"{"id":21,"method":"Runtime.addBinding","params":{"name":"rtBridge"},"sessionId":"S1"}"#,
            r#"{"id":22,"method":"Page.removeScriptToEvaluateOnNewDocument","params":{"identifier":"1"},"sessionId":"S1"}"#,
            r#"{"id":23,"method":"Page.navigate","params":{"url":"https://teams.cloud.microsoft/"},"sessionId":"S1"}"#,
            r#"{"id":24,"method":"Page.navigate","params":{"url":"https://teams.cloud.microsoft.mcas.ms/"},"sessionId":"S1"}"#,
        ] {
            assert_eq!(check(msg.as_bytes()), Action::Forward, "{msg}");
        }
    }

    #[test]
    fn tricks_end_the_connection() {
        for msg in [
            r#"{"id":12,"method":"Page.enable","method":"Target.createTarget"}"#,
            r#"{"id":13,"method":"Page.navigate","params":{"url":"https://outlook.office.com/","url":"file:///etc/passwd"}}"#,
            r#"{"method":"Page.enable"}"#,
            r#"[1,2]"#,
            "not json",
        ] {
            assert!(matches!(check(msg.as_bytes()), Action::Close(_)), "{msg}");
        }
    }
}
