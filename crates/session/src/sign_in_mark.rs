// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The sign-in window says for which account it is: a small fixed bar at the top of
//! every page in it and the window title, and the known address as login_hint on the
//! microsoft sign-in page. With more accounts the bare window did not tell.

use serde_json::json;
use url::Url;

use crate::cdp::Cdp;

/// the text of the bar, the address only when the name is not the same
pub(crate) fn bar_text(name: Option<&str>, address: Option<&str>) -> Option<String> {
    let name = name.map(str::trim).filter(|s| !s.is_empty());
    let address = address.map(str::trim).filter(|s| !s.is_empty());
    let who = match (name, address) {
        (Some(n), Some(a)) if !n.eq_ignore_ascii_case(a) => format!("{n} ({a})"),
        (Some(n), _) => n.to_owned(),
        (None, Some(a)) => a.to_owned(),
        (None, None) => return None,
    };
    Some(lang::tr!("Kopermail: sign in for {who}", who = who))
}

/// The script for every new document of the window. The text goes in as a json string
/// and lands in textContent, never as html. The page title gets the account in front.
pub(crate) fn bar_script(text: &str) -> String {
    let quoted = serde_json::to_string(text).unwrap_or_else(|_| "\"Kopermail\"".into());
    format!(
        r#"(() => {{
  const text = {quoted};
  const id = "kopermail-sign-in-bar";
  const put = () => {{
    if (!document.documentElement || document.getElementById(id)) return;
    const bar = document.createElement("div");
    bar.id = id;
    bar.textContent = text;
    bar.style.cssText = "position:fixed;top:0;left:0;right:0;z-index:2147483647;" +
      "padding:6px 12px;font:600 13px/1.4 system-ui,sans-serif;color:#fff;" +
      "background:#b35c1e;text-align:center;pointer-events:none;" +
      "box-shadow:0 1px 4px rgba(0,0,0,.3)";
    document.documentElement.appendChild(bar);
  }};
  const title = () => {{
    if (!document.title.startsWith(text)) document.title = text + " - " + document.title;
  }};
  put();
  title();
  document.addEventListener("DOMContentLoaded", () => {{ put(); title(); }});
  setInterval(() => {{ put(); title(); }}, 1000);
}})();"#
    )
}

/// The bar in the window now and on every page it loads later. Best effort: without
/// it the sign-in still works.
pub(crate) async fn mark_window(cdp: &Cdp, session: &str, text: &str) {
    let source = bar_script(text);
    let added = cdp
        .call(
            "Page.addScriptToEvaluateOnNewDocument",
            json!({ "source": source }),
            Some(session),
        )
        .await;
    if let Err(e) = added {
        tracing::warn!("sign-in bar not added: {e:#}");
        return;
    }
    if let Err(e) = cdp
        .call(
            "Runtime.evaluate",
            json!({ "expression": source }),
            Some(session),
        )
        .await
    {
        tracing::debug!("sign-in bar not on the open page: {e:#}");
    }
}

/// The authorize url of microsoft with the address as login_hint, None when it is no
/// such url or it has one already. Only the v2 / v1 authorize of
/// login.microsoftonline.com, other pages are left alone.
pub(crate) fn with_login_hint(url: &str, hint: Option<&str>) -> Option<String> {
    let hint = hint.map(str::trim).filter(|h| h.contains('@'))?;
    let mut u = Url::parse(url).ok()?;
    if u.host_str()? != "login.microsoftonline.com" || !u.path().ends_with("/authorize") {
        return None;
    }
    if u.query_pairs()
        .any(|(k, _)| k == "login_hint" || k == "prompt")
    {
        return None;
    }
    // a authorize that came as form post has its params in the body, not in the url:
    // opening the url again lost them and microsoft said AADSTS900144 (no client_id)
    if !u
        .query_pairs()
        .any(|(k, v)| k == "client_id" && !v.is_empty())
    {
        return None;
    }
    u.query_pairs_mut().append_pair("login_hint", hint);
    Some(u.into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_bar_names_the_account() {
        assert_eq!(
            bar_text(Some("Dana"), Some("dana@x.example")).as_deref(),
            Some("Kopermail: sign in for Dana (dana@x.example)")
        );
        assert_eq!(
            bar_text(None, Some("dana@x.example")).as_deref(),
            Some("Kopermail: sign in for dana@x.example")
        );
        assert_eq!(bar_text(Some(" "), None), None);
    }

    #[test]
    fn the_text_is_a_json_string_in_the_script() {
        let s = bar_script("a \"quote\" </script> \\ x");
        assert!(s.contains(r#"const text = "a \"quote\" </script> \\ x";"#));
        assert!(s.contains("textContent"));
        assert!(!s.contains("innerHTML"));
    }

    #[test]
    fn login_hint_only_on_the_authorize_page() {
        let auth =
            "https://login.microsoftonline.com/common/oauth2/v2.0/authorize?client_id=x&state=y";
        let got = with_login_hint(auth, Some("dana@x.example")).unwrap_or_default();
        assert!(got.ends_with("&login_hint=dana%40x.example"));
        assert_eq!(with_login_hint(&got, Some("dana@x.example")), None);
        assert_eq!(with_login_hint(auth, None), None);
        assert_eq!(with_login_hint(auth, Some("no-address")), None);
        assert_eq!(
            with_login_hint(
                "https://login.microsoftonline.com/common/login",
                Some("a@b.c")
            ),
            None
        );
        assert_eq!(
            with_login_hint(
                "https://evil.example/common/oauth2/v2.0/authorize?a=1",
                Some("a@b.c")
            ),
            None
        );
        let picked = format!("{auth}&prompt=select_account");
        assert_eq!(with_login_hint(&picked, Some("a@b.c")), None);
        // form post: the params are in the body, the url alone is no good
        let posted = "https://login.microsoftonline.com/common/oauth2/v2.0/authorize";
        assert_eq!(with_login_hint(posted, Some("a@b.c")), None);
        let empty = "https://login.microsoftonline.com/common/oauth2/authorize?client_id=&x=1";
        assert_eq!(with_login_hint(empty, Some("a@b.c")), None);
    }
}
