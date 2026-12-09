// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Mailbox wide settings that live on the server: categories, automatic replies (out of
//! office) and inbox rules.

use anyhow::{Context, Result, bail};
use serde_json::{Map, Value, json};
use session::Method;

use crate::actions::req;
use crate::api::MailApi;
use crate::compose::bare_address;
use crate::parse::{field, recipients};
use crate::sync::{API, encode_segment};

const MAX_TEXT: usize = 64 * 1024;
const MAX_WORDS: usize = 50;
const MAX_NAME: usize = 255;

fn s(v: &Value, k: &str) -> String {
    field(v, k)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned()
}

fn list(v: &Value, k: &str) -> Vec<String> {
    field(v, k)
        .and_then(Value::as_array)
        .map(|l| {
            l.iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default()
}

// ---------- categories

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Category {
    pub name: String,
    /// outlook preset, "preset0" (red) .. "preset24", or "none"
    pub color: String,
}

/// The outlook rest endpoint calls it /me/MasterCategories, graph /me/outlook/...; the
/// first gave http 400 on the second, so that one only when the first fails
async fn master_categories(api: &impl MailApi) -> Result<Value> {
    match api.get_json(&format!("{API}/mastercategories")).await {
        Ok(v) => Ok(v),
        Err(e) => {
            tracing::debug!("categories on /mastercategories: {e:#}");
            api.get_json(&format!("{API}/outlook/mastercategories"))
                .await
        }
    }
}

pub async fn categories(api: &impl MailApi) -> Result<Vec<Category>> {
    let v = master_categories(api).await?;
    Ok(field(&v, "value")
        .and_then(Value::as_array)
        .map(|l| {
            l.iter()
                .map(|c| Category {
                    name: s(c, "DisplayName").chars().take(MAX_NAME).collect(),
                    color: s(c, "Color"),
                })
                .filter(|c| !c.name.is_empty())
                .collect()
        })
        .unwrap_or_default())
}

/// A new master category, outlook gives it the colour. Name rules like outlook: not
/// empty, no comma or semicolon (those split the category list of a mail).
pub async fn create_category(api: &impl MailApi, name: &str, color_preset: u8) -> Result<Category> {
    let name = name.trim();
    if name.is_empty() || name.chars().count() > MAX_NAME {
        anyhow::bail!("a category needs a name of at most {MAX_NAME} characters");
    }
    if name.contains([',', ';']) || name.chars().any(char::is_control) {
        anyhow::bail!("a category name can not have , or ;");
    }
    let color = format!("preset{}", color_preset.min(24));
    let body = serde_json::json!({ "DisplayName": name, "Color": color });
    api.request(crate::actions::req(
        session::Method::Post,
        format!("{API}/mastercategories"),
        Some(body),
    ))
    .await?;
    Ok(Category {
        name: name.to_owned(),
        color,
    })
}

// ---------- automatic replies

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AutoReplyStatus {
    #[default]
    Disabled,
    AlwaysEnabled,
    Scheduled,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Audience {
    None,
    ContactsOnly,
    #[default]
    All,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct AutoReplies {
    pub status: AutoReplyStatus,
    pub audience: Audience,
    /// html, like outlook web stores it
    pub internal: String,
    pub external: String,
    /// unix seconds, utc. Only used when scheduled.
    pub start: Option<i64>,
    pub end: Option<i64>,
}

fn parse_time(v: Option<&Value>) -> Option<i64> {
    let dt = field(v?, "DateTime")?.as_str()?;
    let zone = v
        .and_then(|v| field(v, "TimeZone"))
        .and_then(Value::as_str)
        .unwrap_or("UTC");
    // outlook answers in the zone of the mailbox when it is not utc, keep it simple:
    // only utc is read exactly, anything else counts as utc too
    if !zone.eq_ignore_ascii_case("utc") {
        tracing::debug!("auto reply time in zone {zone}, read as utc");
    }
    let trimmed = dt.split('.').next().unwrap_or(dt);
    chrono::NaiveDateTime::parse_from_str(trimmed, "%Y-%m-%dT%H:%M:%S")
        .ok()
        .map(|t| t.and_utc().timestamp())
}

fn time_json(ts: i64) -> Result<Value> {
    let t = chrono::DateTime::from_timestamp(ts, 0).context("time out of range")?;
    Ok(json!({ "DateTime": t.format("%Y-%m-%dT%H:%M:%S").to_string(), "TimeZone": "UTC" }))
}

pub async fn auto_replies(api: &impl MailApi) -> Result<AutoReplies> {
    let v = api
        .get_json(&format!("{API}/MailboxSettings/AutomaticRepliesSetting"))
        .await?;
    // the property path answers the object itself, older servers wrap it
    let a = field(&v, "AutomaticRepliesSetting").unwrap_or(&v);
    let status = match s(a, "Status").to_ascii_lowercase().as_str() {
        "alwaysenabled" => AutoReplyStatus::AlwaysEnabled,
        "scheduled" => AutoReplyStatus::Scheduled,
        _ => AutoReplyStatus::Disabled,
    };
    let audience = match s(a, "ExternalAudience").to_ascii_lowercase().as_str() {
        "none" => Audience::None,
        "contactsonly" => Audience::ContactsOnly,
        _ => Audience::All,
    };
    Ok(AutoReplies {
        status,
        audience,
        internal: s(a, "InternalReplyMessage"),
        external: s(a, "ExternalReplyMessage"),
        start: parse_time(field(a, "ScheduledStartDateTime")),
        end: parse_time(field(a, "ScheduledEndDateTime")),
    })
}

pub(crate) fn auto_replies_json(a: &AutoReplies) -> Result<Value> {
    if a.internal.len() > MAX_TEXT || a.external.len() > MAX_TEXT {
        bail!("the reply text is too long");
    }
    let status = match a.status {
        AutoReplyStatus::Disabled => "Disabled",
        AutoReplyStatus::AlwaysEnabled => "AlwaysEnabled",
        AutoReplyStatus::Scheduled => "Scheduled",
    };
    let audience = match a.audience {
        Audience::None => "None",
        Audience::ContactsOnly => "ContactsOnly",
        Audience::All => "All",
    };
    let mut setting = json!({
        "Status": status,
        "ExternalAudience": audience,
        "InternalReplyMessage": a.internal,
        "ExternalReplyMessage": a.external,
    });
    if a.status == AutoReplyStatus::Scheduled {
        let (Some(start), Some(end)) = (a.start, a.end) else {
            bail!("a scheduled reply needs a start and an end");
        };
        if end <= start {
            bail!("the end must be after the start");
        }
        setting["ScheduledStartDateTime"] = time_json(start)?;
        setting["ScheduledEndDateTime"] = time_json(end)?;
    }
    Ok(json!({ "AutomaticRepliesSetting": setting }))
}

pub async fn set_auto_replies(api: &impl MailApi, a: &AutoReplies) -> Result<()> {
    let body = auto_replies_json(a)?;
    api.request(req(
        Method::Patch,
        format!("{API}/MailboxSettings"),
        Some(body),
    ))
    .await?;
    Ok(())
}

// ---------- rules

/// The part of an inbox rule this app can show and edit. Rules with conditions or
/// actions outside of this are shown read only (`complex`), outlook web can edit them.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Rule {
    pub id: String,
    pub name: String,
    pub enabled: bool,
    pub sequence: u32,
    pub from: Vec<String>,
    pub sender_contains: Vec<String>,
    pub subject_contains: Vec<String>,
    pub body_contains: Vec<String>,
    pub sent_to: Vec<String>,
    pub recipient_contains: Vec<String>,
    pub me: SentMe,
    pub move_to: Option<String>,
    pub delete: bool,
    pub mark_read: bool,
    pub flag: bool,
    pub categories: Vec<String>,
    pub forward_to: Vec<String>,
    pub stop: bool,
    pub complex: bool,
    /// only for rules that run in this app: Some(true) to Focused, Some(false) to Other
    pub focus: Option<bool>,
    /// only local rules: the whole mail is bigger than this many KB
    pub size_over_kb: Option<u32>,
    /// only local rules: the whole mail is smaller than this many KB
    pub size_under_kb: Option<u32>,
    /// only local rules: the "contains" fields are regex patterns, not words
    pub regex: bool,
}

/// Where the mailbox owner has to be in the recipients. The server has one bool per
/// choice, only one of them can be set in the form.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SentMe {
    #[default]
    Any,
    To,
    Cc,
    ToOrCc,
    OnlyMe,
}

impl SentMe {
    pub const ALL: [SentMe; 5] = [
        SentMe::Any,
        SentMe::To,
        SentMe::Cc,
        SentMe::ToOrCc,
        SentMe::OnlyMe,
    ];

    /// The server predicate, none for `Any`.
    pub fn key(self) -> Option<&'static str> {
        match self {
            SentMe::Any => None,
            SentMe::To => Some("SentToMe"),
            SentMe::Cc => Some("SentCcMe"),
            SentMe::ToOrCc => Some("SentToOrCcMe"),
            SentMe::OnlyMe => Some("SentOnlyToMe"),
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            SentMe::Any => "Anywhere",
            SentMe::To => "To",
            SentMe::Cc => "Cc",
            SentMe::ToOrCc => "To or Cc",
            SentMe::OnlyMe => "Only me",
        }
    }
}

const KNOWN_CONDITIONS: [&str; 10] = [
    "FromAddresses",
    "SenderContains",
    "SubjectContains",
    "BodyContains",
    "SentToAddresses",
    "RecipientContains",
    "SentToMe",
    "SentCcMe",
    "SentToOrCcMe",
    "SentOnlyToMe",
];

/// The set "I'm in" bools, more then one set can not be shown in the form.
fn sent_me(c: Option<&Value>) -> (SentMe, bool) {
    let set: Vec<SentMe> = SentMe::ALL
        .into_iter()
        .filter(|m| {
            m.key().is_some_and(|k| {
                c.and_then(|c| field(c, k)).and_then(Value::as_bool) == Some(true)
            })
        })
        .collect();
    (set.first().copied().unwrap_or_default(), set.len() > 1)
}
const KNOWN_ACTIONS: [&str; 7] = [
    "MoveToFolder",
    "Delete",
    "MarkAsRead",
    "MarkImportance",
    "AssignCategories",
    "ForwardTo",
    "StopProcessingRules",
];

fn has_unknown(v: Option<&Value>, known: &[&str]) -> bool {
    v.and_then(Value::as_object).is_some_and(|o| {
        o.iter().any(|(k, val)| {
            let empty = val.is_null()
                || val.as_array().is_some_and(Vec::is_empty)
                || val.as_bool() == Some(false);
            !empty && !k.starts_with('@') && !known.iter().any(|n| n.eq_ignore_ascii_case(k))
        })
    })
}

pub(crate) fn parse_rules(v: &Value) -> Vec<Rule> {
    let Some(items) = field(v, "value").and_then(Value::as_array) else {
        return Vec::new();
    };
    let mut rules: Vec<Rule> = items
        .iter()
        .filter_map(|r| {
            let id = s(r, "Id");
            if id.is_empty() {
                return None;
            }
            let c = field(r, "Conditions");
            let a = field(r, "Actions");
            let words = |k: &str| c.map(|c| list(c, k)).unwrap_or_default();
            let (me, many_me) = sent_me(c);
            let flag = |k: &str| {
                a.and_then(|a| field(a, k))
                    .and_then(Value::as_bool)
                    .unwrap_or(false)
            };
            Some(Rule {
                id,
                name: s(r, "DisplayName"),
                enabled: field(r, "IsEnabled")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
                sequence: field(r, "Sequence")
                    .and_then(Value::as_u64)
                    .and_then(|n| u32::try_from(n).ok())
                    .unwrap_or(0),
                from: c
                    .map(|c| recipients(c, "FromAddresses"))
                    .unwrap_or_default(),
                sender_contains: words("SenderContains"),
                subject_contains: words("SubjectContains"),
                body_contains: words("BodyContains"),
                sent_to: c
                    .map(|c| recipients(c, "SentToAddresses"))
                    .unwrap_or_default(),
                recipient_contains: words("RecipientContains"),
                me,
                move_to: a.map(|a| s(a, "MoveToFolder")).filter(|f| !f.is_empty()),
                delete: flag("Delete"),
                mark_read: flag("MarkAsRead"),
                flag: a.is_some_and(|a| s(a, "MarkImportance").eq_ignore_ascii_case("high")),
                categories: a.map(|a| list(a, "AssignCategories")).unwrap_or_default(),
                forward_to: a.map(|a| recipients(a, "ForwardTo")).unwrap_or_default(),
                stop: flag("StopProcessingRules"),
                complex: many_me
                    || has_unknown(c, &KNOWN_CONDITIONS)
                    || has_unknown(a, &KNOWN_ACTIONS)
                    || field(r, "Exceptions").is_some_and(|e| has_unknown(Some(e), &[])),
                ..Rule::default()
            })
        })
        .collect();
    rules.sort_by_key(|r| r.sequence);
    rules
}

fn rules_path() -> String {
    format!("{API}/mailfolders/inbox/messagerules")
}

pub async fn rules(api: &impl MailApi) -> Result<Vec<Rule>> {
    Ok(parse_rules(&api.get_json(&rules_path()).await?))
}

fn words(list: &[String]) -> Result<Vec<String>> {
    if list.len() > MAX_WORDS {
        bail!("too many words in one condition");
    }
    Ok(list
        .iter()
        .map(|w| {
            w.trim()
                .chars()
                .filter(|c| !c.is_control())
                .take(MAX_NAME)
                .collect::<String>()
        })
        .filter(|w| !w.is_empty())
        .collect())
}

fn addresses(list: &[String]) -> Result<Vec<Value>> {
    list.iter()
        .map(|r| {
            let a = bare_address(r).with_context(|| format!("not a mail address: {r}"))?;
            Ok(json!({ "EmailAddress": { "Address": a } }))
        })
        .collect()
}

pub(crate) fn rule_json(r: &Rule) -> Result<Value> {
    let name: String = r.name.trim().chars().take(MAX_NAME).collect();
    if name.is_empty() {
        bail!("the rule needs a name");
    }
    let mut cond = Map::new();
    if !r.from.is_empty() {
        cond.insert("FromAddresses".into(), Value::Array(addresses(&r.from)?));
    }
    if !r.sent_to.is_empty() {
        cond.insert("SentToAddresses".into(), Value::Array(addresses(&r.sent_to)?));
    }
    if let Some(k) = r.me.key() {
        cond.insert(k.into(), json!(true));
    }
    for (k, v) in [
        ("SenderContains", &r.sender_contains),
        ("SubjectContains", &r.subject_contains),
        ("BodyContains", &r.body_contains),
        ("RecipientContains", &r.recipient_contains),
    ] {
        let w = words(v)?;
        if !w.is_empty() {
            cond.insert(k.into(), json!(w));
        }
    }
    if cond.is_empty() {
        bail!("the rule needs at least one condition");
    }
    let mut act = Map::new();
    if let Some(f) = r.move_to.as_ref().filter(|f| !f.is_empty()) {
        act.insert("MoveToFolder".into(), json!(f));
    }
    if r.delete {
        act.insert("Delete".into(), json!(true));
    }
    if r.mark_read {
        act.insert("MarkAsRead".into(), json!(true));
    }
    if r.flag {
        act.insert("MarkImportance".into(), json!("High"));
    }
    if !r.categories.is_empty() {
        act.insert("AssignCategories".into(), json!(words(&r.categories)?));
    }
    if !r.forward_to.is_empty() {
        act.insert("ForwardTo".into(), Value::Array(addresses(&r.forward_to)?));
    }
    if act.is_empty() {
        bail!("the rule needs at least one action");
    }
    if r.stop {
        act.insert("StopProcessingRules".into(), json!(true));
    }
    Ok(json!({
        "DisplayName": name,
        "Sequence": r.sequence.max(1),
        "IsEnabled": r.enabled,
        "Conditions": cond,
        "Actions": act,
    }))
}

/// Would the server get a valid rule? Gives the reason when not.
pub fn check_rule(r: &Rule) -> Result<()> {
    rule_json(r).map(|_| ())
}

/// New rule when `r.id` is empty, otherwise the rule is replaced.
pub async fn save_rule(api: &impl MailApi, r: &Rule) -> Result<()> {
    if r.complex {
        bail!("this rule has parts this app does not know, change it in outlook web");
    }
    let body = rule_json(r)?;
    let request = if r.id.is_empty() {
        req(Method::Post, rules_path(), Some(body))
    } else {
        let path = format!("{}/{}", rules_path(), encode_segment(&r.id));
        req(Method::Patch, path, Some(body))
    };
    api.request(request).await?;
    Ok(())
}

pub async fn enable_rule(api: &impl MailApi, id: &str, enabled: bool) -> Result<()> {
    let path = format!("{}/{}", rules_path(), encode_segment(id));
    api.request(req(
        Method::Patch,
        path,
        Some(json!({ "IsEnabled": enabled })),
    ))
    .await?;
    Ok(())
}

pub async fn delete_rule(api: &impl MailApi, id: &str) -> Result<()> {
    let path = format!("{}/{}", rules_path(), encode_segment(id));
    api.request(req(Method::Delete, path, None)).await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::actions::tests::{Recorder, block_on};

    #[test]
    fn auto_replies_round_trip() {
        let api = Recorder {
            answer: Some(
                json!({"Status": "Scheduled", "ExternalAudience": "ContactsOnly",
                "InternalReplyMessage": "<p>away</p>",
                "ScheduledStartDateTime": {"DateTime": "2026-12-01T08:00:00.0000000", "TimeZone": "UTC"},
                "ScheduledEndDateTime": {"DateTime": "2026-12-05T17:00:00", "TimeZone": "UTC"}}),
            ),
            ..Default::default()
        };
        let a = block_on(auto_replies(&api)).unwrap();
        assert_eq!(a.status, AutoReplyStatus::Scheduled);
        assert_eq!(a.audience, Audience::ContactsOnly);
        assert!(a.start.unwrap() < a.end.unwrap());
        let j = auto_replies_json(&a).unwrap();
        assert_eq!(
            j["AutomaticRepliesSetting"]["ScheduledStartDateTime"]["DateTime"],
            "2026-12-01T08:00:00"
        );
        let bad = AutoReplies {
            end: a.start,
            ..a.clone()
        };
        assert!(auto_replies_json(&bad).is_err());
        let off = AutoReplies::default();
        assert!(
            auto_replies_json(&off).unwrap()["AutomaticRepliesSetting"]
                .get("ScheduledStartDateTime")
                .is_none()
        );
    }

    #[test]
    fn rules_parse_and_build() {
        let v = json!({"value": [
            {"Id": "r2", "DisplayName": "News", "Sequence": 2, "IsEnabled": true,
             "Conditions": {"SenderContains": ["news"]}, "Actions": {"MoveToFolder": "f1", "StopProcessingRules": true}},
            {"Id": "r1", "DisplayName": "Odd", "Sequence": 1,
             "Conditions": {"HeaderContains": ["x"]}, "Actions": {"MarkAsRead": true}}
        ]});
        let r = parse_rules(&v);
        assert_eq!(r[0].id, "r1");
        assert!(r[0].complex && !r[1].complex);
        assert_eq!(r[1].move_to.as_deref(), Some("f1"));
        let j = rule_json(&r[1]).unwrap();
        assert_eq!(j["Conditions"]["SenderContains"][0], "news");
        assert_eq!(j["Actions"]["StopProcessingRules"], true);
        assert!(
            rule_json(&Rule {
                name: "x".into(),
                ..Rule::default()
            })
            .is_err()
        );
        let api = Recorder::default();
        assert!(block_on(save_rule(&api, &r[0])).is_err());
        block_on(save_rule(
            &api,
            &Rule {
                id: String::new(),
                ..r[1].clone()
            },
        ))
        .unwrap();
        assert_eq!(api.calls.lock().unwrap()[0].method, Method::Post);
    }

    #[test]
    fn rules_recipient_conditions_round_trip() {
        let v = json!({"value": [
            {"Id": "r1", "DisplayName": "Team", "Sequence": 1, "IsEnabled": true,
             "Conditions": {
                "SentToAddresses": [{"EmailAddress": {"Address": "team@example.com"}}],
                "RecipientContains": ["example.org"],
                "SentCcMe": true,
                "SentToMe": false},
             "Actions": {"MarkAsRead": true}}
        ]});
        let r = parse_rules(&v);
        assert!(!r[0].complex);
        assert_eq!(r[0].sent_to, vec!["team@example.com".to_string()]);
        assert_eq!(r[0].recipient_contains, vec!["example.org".to_string()]);
        assert_eq!(r[0].me, SentMe::Cc);
        let j = rule_json(&r[0]).unwrap();
        let c = &j["Conditions"];
        assert_eq!(c["SentToAddresses"][0]["EmailAddress"]["Address"], "team@example.com");
        assert_eq!(c["RecipientContains"][0], "example.org");
        assert_eq!(c["SentCcMe"], true);
        assert!(c.get("SentToMe").is_none());
        // and back again gives the same rule
        let again = parse_rules(&json!({"value": [{
            "Id": "r1", "DisplayName": j["DisplayName"], "Sequence": 1, "IsEnabled": true,
            "Conditions": j["Conditions"], "Actions": j["Actions"]}]}));
        assert_eq!(again[0], r[0]);
    }

    #[test]
    fn rules_sent_me_choices() {
        for m in SentMe::ALL {
            let rule = Rule {
                name: "x".into(),
                me: m,
                mark_read: true,
                subject_contains: vec!["a".into()],
                ..Rule::default()
            };
            let j = rule_json(&rule).unwrap();
            let set: Vec<&str> = ["SentToMe", "SentCcMe", "SentToOrCcMe", "SentOnlyToMe"]
                .into_iter()
                .filter(|k| j["Conditions"].get(*k).is_some())
                .collect();
            assert_eq!(set, m.key().into_iter().collect::<Vec<_>>());
            let back = parse_rules(&json!({"value": [{"Id": "1", "DisplayName": "x",
                "Conditions": j["Conditions"], "Actions": j["Actions"]}]}));
            assert_eq!(back[0].me, m);
            assert!(!back[0].complex);
        }
        // only "I'm in" is enough as a condition
        let only = Rule { name: "x".into(), me: SentMe::OnlyMe, mark_read: true, ..Rule::default() };
        assert!(rule_json(&only).is_ok());
        // two of them set is not something the form can show
        let two = parse_rules(&json!({"value": [{"Id": "1", "DisplayName": "x",
            "Conditions": {"SentToMe": true, "SentCcMe": true}, "Actions": {"MarkAsRead": true}}]}));
        assert!(two[0].complex);
        // a bad address is refused
        let bad = Rule { name: "x".into(), sent_to: vec!["nope".into()], mark_read: true, ..Rule::default() };
        assert!(rule_json(&bad).is_err());
    }
}
