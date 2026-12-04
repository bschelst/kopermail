// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Teams presence of a colleague, read from loki (delve) like the persona card of
//! outlook web does it. Work accounts only, the session sends it to the regional
//! loki host the page itself used.

use anyhow::{Result, bail};
use serde_json::Value;

use crate::api::MailApi;
use crate::sync::encode_segment;

/// the activity is a short word like "InACall", more is cut
const MAX_ACTIVITY: usize = 64;
const MAX_SMTP: usize = 254;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Availability {
    Available,
    Busy,
    DoNotDisturb,
    Away,
    BeRightBack,
    Offline,
    Unknown,
}

impl Availability {
    fn parse(s: &str) -> Self {
        match s {
            "Available" | "AvailableIdle" => Self::Available,
            "Busy" | "BusyIdle" => Self::Busy,
            "DoNotDisturb" => Self::DoNotDisturb,
            "Away" => Self::Away,
            "BeRightBack" => Self::BeRightBack,
            "Offline" => Self::Offline,
            _ => Self::Unknown,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Presence {
    pub availability: Availability,
    /// what teams says the person does ("InAMeeting", "Offline"), capped
    pub activity: String,
    pub out_of_office: bool,
    /// unix seconds
    pub last_active: Option<i64>,
}

/// one '@' with something on both sides, no spaces or control characters
fn valid_smtp(smtp: &str) -> bool {
    let Some((local, domain)) = smtp.split_once('@') else {
        return false;
    };
    smtp.len() <= MAX_SMTP
        && !local.is_empty()
        && !domain.is_empty()
        && !domain.contains('@')
        && !smtp.chars().any(|c| c.is_control() || c.is_whitespace())
}

/// 8-4-4-4-12 hex digits
fn valid_guid(id: &str) -> bool {
    let parts: Vec<&str> = id.split('-').collect();
    parts.len() == 5
        && parts
            .iter()
            .zip([8, 4, 4, 4, 12])
            .all(|(p, n)| p.len() == n && p.bytes().all(|b| b.is_ascii_hexdigit()))
}

/// The loki url for one person, every value percent encoded.
fn presence_url(smtp: &str, aad_object_id: &str) -> Result<String> {
    if !valid_smtp(smtp) {
        bail!("not a valid mail address for presence");
    }
    if !valid_guid(aad_object_id) {
        bail!("not a valid object id for presence");
    }
    let mail = encode_segment(smtp);
    let id = encode_segment(aad_object_id);
    Ok(format!(
        "{}userPrincipalName={mail}&smtp={mail}&personaType=User&aadObjectId={id}&recipientType=UserMailbox",
        session::LOKI
    ))
}

/// The presence of one person. Fails with "presence not available yet" as long as
/// the outlook page did not ask loki itself.
pub async fn presence(api: &impl MailApi, smtp: &str, aad_object_id: &str) -> Result<Presence> {
    let url = presence_url(smtp, aad_object_id)?;
    let answer = api.get_json(&url).await?;
    Ok(parse_presence(&answer))
}

fn unix_of(s: &str) -> Option<i64> {
    chrono::DateTime::parse_from_rfc3339(s)
        .ok()
        .map(|t| t.timestamp())
        // a empty date comes as year 1, that is no real time
        .filter(|t| *t > 0)
}

/// The answer of loki, a missing or strange field gives Unknown, never a error.
pub fn parse_presence(v: &Value) -> Presence {
    let p = &v["presence"];
    let availability = p["availability"]
        .as_str()
        .map_or(Availability::Unknown, Availability::parse);
    let activity = p["activity"]
        .as_str()
        .unwrap_or_default()
        .chars()
        .filter(|c| !c.is_control())
        .take(MAX_ACTIVITY)
        .collect();
    Presence {
        availability,
        activity,
        out_of_office: p["calendarData"]["isOutOfOffice"].as_bool().unwrap_or(false),
        last_active: p["lastActiveTime"].as_str().and_then(unix_of),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::actions::tests::block_on;
    use crate::testkit::Routes;
    use serde_json::json;

    const ID: &str = "0b1c2d3e-4f50-6172-8394-a5b6c7d8e9f0";

    #[test]
    fn reads_the_captured_answer() {
        let v = json!({
            "presence": {
                "aadObjectId": ID,
                "availability": "Offline",
                "calendarData": {"isOutOfOffice": false},
                "activity": "Offline",
                "lastActiveTime": "2026-11-05T10:35:50.14Z"
            },
            "mri": "8:orgid:x",
            "aadObjectId": ID,
            "etag": "e",
            "etagMatch": false
        });
        let p = parse_presence(&v);
        assert_eq!(p.availability, Availability::Offline);
        assert_eq!(p.activity, "Offline");
        assert!(!p.out_of_office);
        assert_eq!(p.last_active, Some(1_793_874_950));
    }

    #[test]
    fn busy_out_of_office_and_unknown() {
        let v = json!({"presence": {
            "availability": "BusyIdle",
            "activity": "InAMeeting",
            "calendarData": {"isOutOfOffice": true}
        }});
        let p = parse_presence(&v);
        assert_eq!(p.availability, Availability::Busy);
        assert_eq!(p.activity, "InAMeeting");
        assert!(p.out_of_office);
        assert_eq!(p.last_active, None);

        let odd = parse_presence(&json!({"presence": {
            "availability": "PresenceUnknown",
            "activity": "x".repeat(500),
            "lastActiveTime": "0001-01-01T00:00:00Z"
        }}));
        assert_eq!(odd.availability, Availability::Unknown);
        assert_eq!(odd.activity.len(), MAX_ACTIVITY);
        assert_eq!(odd.last_active, None);

        let empty = parse_presence(&json!({}));
        assert_eq!(empty.availability, Availability::Unknown);
        assert!(empty.activity.is_empty());
        assert_eq!(Availability::parse("DoNotDisturb"), Availability::DoNotDisturb);
        assert_eq!(Availability::parse("BeRightBack"), Availability::BeRightBack);
        assert_eq!(Availability::parse("Away"), Availability::Away);
        assert_eq!(Availability::parse("Available"), Availability::Available);
    }

    #[test]
    fn url_is_encoded_and_checked() {
        let u = presence_url("jan.de+test@x.com", ID).unwrap();
        assert!(u.starts_with(session::LOKI));
        assert!(u.contains("smtp=jan.de%2Btest%40x.com&"));
        assert!(u.contains(&format!("aadObjectId={ID}&")));
        assert!(!u.contains('#') && !u.contains(' '));
        for bad in ["", "a", "@x.com", "a@", "a@b@c", "a b@x.com", "a\r\n@x.com"] {
            assert!(presence_url(bad, ID).is_err(), "{bad}");
        }
        assert!(presence_url(&format!("{}@x.com", "a".repeat(260)), ID).is_err());
        for bad in ["", "abc", "0b1c2d3e4f5061728394a5b6c7d8e9f0", "0b1c2d3e-4f50-6172-8394-a5b6c7d8e9fz", "../x"] {
            assert!(presence_url("a@x.com", bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn asks_loki_and_parses() {
        let api = Routes::new(vec![(
            session::LOKI,
            Ok(json!({"presence": {"availability": "Available", "activity": "Available"}})),
        )]);
        let p = block_on(presence(&api, "a@x.com", ID)).unwrap();
        assert_eq!(p.availability, Availability::Available);
        assert_eq!(api.paths().len(), 1);
        assert!(block_on(presence(&api, "bad", ID)).is_err());
        assert_eq!(api.paths().len(), 1);
    }
}
