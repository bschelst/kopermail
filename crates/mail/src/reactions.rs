// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Outlook reactions (like, heart, ...) on a mail of a work account, read only. There is
//! no reaction field in the api, exchange keeps them in named extended properties:
//! the total, my own reaction and a binary summary with who reacted (reactions_blob).

use anyhow::{Result, bail};
use base64::Engine as _;
use serde_json::Value;
use session::Method;

use crate::actions::{message_path, req};
use crate::api::MailApi;
use crate::parse::field;

const SET: &str = "{41F28F13-83F4-4114-A584-EEDB5A6B0BFF}";
pub const COUNT_PROP: &str = "Integer {41F28F13-83F4-4114-A584-EEDB5A6B0BFF} Name ReactionsCount";
pub const OWNER_PROP: &str =
    "String {41F28F13-83F4-4114-A584-EEDB5A6B0BFF} Name OwnerReactionType";
pub const SUMMARY_PROP: &str =
    "Binary {41F28F13-83F4-4114-A584-EEDB5A6B0BFF} Name ReactionsSummary";
/// a total above this is nonsense from the server
const MAX_TOTAL: u32 = 100_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum ReactionKind {
    Like,
    Heart,
    Celebrate,
    Laugh,
    Surprised,
    Sad,
}

impl ReactionKind {
    pub const ALL: [Self; 6] = [
        Self::Like,
        Self::Heart,
        Self::Celebrate,
        Self::Laugh,
        Self::Surprised,
        Self::Sad,
    ];

    pub fn emoji(self) -> &'static str {
        match self {
            Self::Like => "👍",
            Self::Heart => "❤️",
            Self::Celebrate => "🎉",
            Self::Laugh => "😆",
            Self::Surprised => "😲",
            Self::Sad => "😢",
        }
    }

    /// the word outlook uses ("like"), also the title of the card
    pub fn name(self) -> &'static str {
        match self {
            Self::Like => "Like",
            Self::Heart => "Heart",
            Self::Celebrate => "Celebrate",
            Self::Laugh => "Laugh",
            Self::Surprised => "Surprised",
            Self::Sad => "Sad",
        }
    }

    pub fn from_name(s: &str) -> Option<Self> {
        let s = s.trim();
        Self::ALL.into_iter().find(|k| k.name().eq_ignore_ascii_case(s))
    }

    /// The kind of an emoji, with or without the variation selector or a skin tone.
    pub fn from_emoji(s: &str) -> Option<Self> {
        let bare: String = s
            .trim()
            .chars()
            .filter(|c| *c != '\u{FE0F}' && !('\u{1F3FB}'..='\u{1F3FF}').contains(c))
            .collect();
        if bare.is_empty() {
            return None;
        }
        Self::ALL
            .into_iter()
            .find(|k| k.emoji().trim_end_matches('\u{FE0F}') == bare)
    }

    fn parse(s: &str) -> Option<Self> {
        Self::from_name(s).or_else(|| Self::from_emoji(s))
    }
}

/// One person who reacted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reactor {
    pub name: String,
    pub address: String,
    pub kind: ReactionKind,
    /// unix seconds, None when the blob had no good time
    pub at: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Reactions {
    pub total: u32,
    /// per kind, in the order of ALL, only the ones above 0
    pub counts: Vec<(ReactionKind, u32)>,
    /// my own reaction
    pub mine: Option<ReactionKind>,
    /// who, when the summary could be read
    pub who: Vec<Reactor>,
}

impl Reactions {
    pub fn is_empty(&self) -> bool {
        self.total == 0 && self.counts.is_empty() && self.mine.is_none()
    }

    /// the people with this kind
    pub fn of_kind(&self, k: ReactionKind) -> impl Iterator<Item = &Reactor> {
        self.who.iter().filter(move |r| r.kind == k)
    }
}

/// The three properties url-encoded for an $expand.
pub(crate) fn expand_filter(props: &[&str]) -> String {
    let ors: Vec<String> = props
        .iter()
        .map(|p| {
            let p = p.replace(' ', "%20").replace('{', "%7B").replace('}', "%7D");
            format!("PropertyId%20eq%20'{p}'")
        })
        .collect();
    format!(
        "SingleValueExtendedProperties($filter={})",
        ors.join("%20or%20")
    )
}

pub(crate) fn all_props_expand() -> String {
    expand_filter(&[COUNT_PROP, OWNER_PROP, SUMMARY_PROP])
}

/// Is this property id the named one `name` of the reaction set? The server may write
/// the guid in lower case or the type with an other case.
fn is_prop(id: &str, name: &str) -> bool {
    let id = id.to_ascii_lowercase();
    id.contains(&SET.to_ascii_lowercase())
        && id.ends_with(&format!("name {}", name.to_ascii_lowercase()))
}

/// The value of one reaction property of a mail json.
fn prop<'a>(m: &'a Value, name: &str) -> Option<&'a Value> {
    field(m, "SingleValueExtendedProperties")?
        .as_array()?
        .iter()
        .take(50)
        .find(|p| {
            field(p, "PropertyId")
                .or_else(|| field(p, "Id"))
                .and_then(Value::as_str)
                .is_some_and(|id| is_prop(id, name))
        })
        .and_then(|p| field(p, "Value"))
}

/// The total (ReactionsCount) of a mail json, None when it is not there.
pub fn total_of(m: &Value) -> Option<u32> {
    let v = prop(m, "ReactionsCount")?;
    let n = v
        .as_str()
        .and_then(|t| t.trim().parse::<i64>().ok())
        .or_else(|| v.as_i64())?;
    u32::try_from(n).ok().filter(|n| *n <= MAX_TOTAL)
}

fn summary_of(m: &Value) -> Option<crate::reactions_blob::Summary> {
    let b64 = prop(m, "ReactionsSummary")?.as_str()?;
    // base64 of the biggest blob we read, a bit of room for padding
    if b64.len() > crate::reactions_blob::MAX_BLOB / 3 * 4 + 8 {
        return None;
    }
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(b64.trim())
        .ok()?;
    crate::reactions_blob::parse(&bytes)
}

/// The reactions out of a mail json. None when it has none at all.
pub fn reactions_of(m: &Value) -> Option<Reactions> {
    let mine = prop(m, "OwnerReactionType")
        .and_then(Value::as_str)
        .and_then(ReactionKind::parse);
    let summary = summary_of(m).unwrap_or_default();
    let mut counts = summary.counts;
    if counts.iter().all(|(_, n)| *n == 0) {
        // no count line: count the people
        counts = ReactionKind::ALL
            .iter()
            .map(|k| (*k, summary.who.iter().filter(|r| r.kind == *k).count() as u32))
            .collect();
    }
    counts.retain(|(_, n)| *n > 0);
    counts.sort_by_key(|(k, _)| *k);
    let sum: u32 = counts.iter().fold(0u32, |a, (_, n)| a.saturating_add(*n));
    let total = total_of(m).unwrap_or(sum);
    let r = Reactions {
        total,
        counts,
        mine,
        who: summary.who,
    };
    (!r.is_empty()).then_some(r)
}

/// `X-MS-Reactions: disallow`: the sender turned reactions off for this mail.
pub fn disallowed(headers: &[(String, String)]) -> bool {
    headers.iter().any(|(n, v)| {
        n.eq_ignore_ascii_case("X-MS-Reactions") && v.trim().eq_ignore_ascii_case("disallow")
    })
}

/// The reactions of one mail, in its own small request (for a sent mail that got one).
pub async fn fetch(api: &impl MailApi, message_id: &str) -> Result<Option<Reactions>> {
    if message_id.is_empty() {
        bail!("no mail");
    }
    let path = format!(
        "{}?$select=Id&$expand={}",
        message_path(message_id),
        all_props_expand()
    );
    let v = api.request(req(Method::Get, path, None)).await?;
    Ok(v.as_ref().and_then(reactions_of))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::actions::tests::block_on;
    use crate::reactions_blob::tests::blob;
    use crate::testkit::Routes;
    use serde_json::json;

    fn mail(props: Vec<(&str, Value)>) -> Value {
        let list: Vec<Value> = props
            .into_iter()
            .map(|(id, v)| json!({"PropertyId": id, "Value": v}))
            .collect();
        json!({"Id": "m1", "SingleValueExtendedProperties": list})
    }

    fn b64(b: &[u8]) -> String {
        base64::engine::general_purpose::STANDARD.encode(b)
    }

    #[test]
    fn kinds_from_names_and_emoji() {
        assert_eq!(ReactionKind::parse("like"), Some(ReactionKind::Like));
        assert_eq!(ReactionKind::parse("❤"), Some(ReactionKind::Heart));
        assert_eq!(ReactionKind::parse("❤️"), Some(ReactionKind::Heart));
        assert_eq!(ReactionKind::parse("👍🏽"), Some(ReactionKind::Like));
        assert_eq!(ReactionKind::parse("🦀"), None);
        assert_eq!(ReactionKind::parse(""), None);
        assert_eq!(ReactionKind::parse("\u{FE0F}"), None);
    }

    #[test]
    fn full_reactions_out_of_the_properties() {
        let b = blob(
            &[("👍", 2), ("❤", 1)],
            &[("👍", "Ann", "ann@x", 1), ("👍", "Me", "me@x", 1), ("❤", "Bob", "bob@x", 1)],
        );
        // the server writes the guid in lower case, that is fine too
        let m = mail(vec![
            (&COUNT_PROP.to_ascii_lowercase(), json!("3")),
            (OWNER_PROP, json!("like")),
            (SUMMARY_PROP, json!(b64(&b))),
        ]);
        let r = reactions_of(&m).unwrap();
        assert_eq!(r.total, 3);
        assert_eq!(r.counts, vec![(ReactionKind::Like, 2), (ReactionKind::Heart, 1)]);
        assert_eq!(r.mine, Some(ReactionKind::Like));
        assert_eq!(r.of_kind(ReactionKind::Heart).count(), 1);
    }

    #[test]
    fn only_a_count_or_nothing() {
        let m = mail(vec![(COUNT_PROP, json!(4))]);
        let r = reactions_of(&m).unwrap();
        assert_eq!((r.total, r.counts.len(), r.who.len()), (4, 0, 0));
        assert_eq!(reactions_of(&json!({"Id": "x"})), None);
        assert_eq!(reactions_of(&mail(vec![(COUNT_PROP, json!("0"))])), None);
        // garbage values
        let bad = mail(vec![
            (COUNT_PROP, json!("-3")),
            (SUMMARY_PROP, json!("%%%not base64")),
            (OWNER_PROP, json!(12)),
        ]);
        assert_eq!(reactions_of(&bad), None);
        let huge = mail(vec![(SUMMARY_PROP, json!("A".repeat(200_000)))]);
        assert_eq!(reactions_of(&huge), None);
        // an other property set with the same name is not ours
        let other = mail(vec![("Integer {00000000-0000-0000-0000-000000000000} Name ReactionsCount", json!(5))]);
        assert_eq!(total_of(&other), None);
    }

    #[test]
    fn disallow_header() {
        let h = |v: &str| vec![("x-ms-reactions".to_owned(), v.to_owned())];
        assert!(disallowed(&h(" Disallow")));
        assert!(!disallowed(&h("allow")));
        assert!(!disallowed(&[]));
    }

    #[test]
    fn fetch_asks_the_three_properties() {
        let m = mail(vec![(COUNT_PROP, json!("1")), (OWNER_PROP, json!("heart"))]);
        let api = Routes::new(vec![("/api/beta/me/messages/m1", Ok(m))]);
        let r = block_on(fetch(&api, "m1")).unwrap().unwrap();
        assert_eq!(r.mine, Some(ReactionKind::Heart));
        let p = &api.paths()[0];
        assert!(p.contains("ReactionsCount") && p.contains("ReactionsSummary"));
        assert!(p.contains("%7B41F28F13") && !p.contains(' '));
        assert!(block_on(fetch(&api, "")).is_err());
    }
}
