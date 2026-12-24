// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Address book lookup for the To, Cc and Bcc fields: the people outlook knows
//! (contacts, the directory, who you mail with), then the own contacts as fallback.

use anyhow::Result;
use serde_json::Value;
use session::FetchRequest;

use crate::api::MailApi;
use crate::parse::field;
use crate::sync::{API, encode_segment};

const MAX_QUERY: usize = 64;
const MAX_NAME: usize = 200;

/// "Name <address>" for each person matching `query`, best first.
pub async fn search_people(api: &impl MailApi, query: &str, top: u32) -> Result<Vec<String>> {
    let q = clean_query(query);
    if q.chars().count() < 2 {
        return Ok(Vec::new());
    }
    let top = top.clamp(1, 25);
    let enc = encode_segment(&q);
    // the people api ranks by how often you mail someone and knows the directory.
    // EmailAddresses only: ScoredEmailAddresses is the graph name, this endpoint
    // refuses the whole request for it (http 400) and nothing came back
    let people =
        format!("{API}/people?$search=%22{enc}%22&$top={top}&$select=DisplayName,EmailAddresses");
    match api.request(FetchRequest::get(people)).await {
        Ok(Some(v)) => {
            let found = parse_people(&v);
            if !found.is_empty() {
                return Ok(found);
            }
        }
        Ok(None) => {}
        // not debug: an empty suggestion list is all the user sees of this
        Err(e) => tracing::warn!("people search failed, only own contacts: {e:#}"),
    }
    // own contacts, the filter only knows simple quotes, doubled inside
    let lit = q.replace('\'', "''");
    let lit = encode_segment(&lit);
    let contacts = format!(
        "{API}/contacts?$filter=startswith(DisplayName,'{lit}')%20or%20startswith(GivenName,'{lit}')%20or%20startswith(Surname,'{lit}')&$top={top}&$select=DisplayName,EmailAddresses"
    );
    Ok(api
        .request(FetchRequest::get(contacts))
        .await?
        .map(|v| parse_people(&v))
        .unwrap_or_default())
}

/// Letters, digits and a few signs of names and addresses, nothing for the query syntax.
fn clean_query(q: &str) -> String {
    q.trim()
        .chars()
        .filter(|c| c.is_alphanumeric() || matches!(c, ' ' | '.' | '@' | '-' | '_' | '\''))
        .take(MAX_QUERY)
        .collect()
}

fn parse_people(v: &Value) -> Vec<String> {
    let Some(list) = field(v, "value").and_then(Value::as_array) else {
        return Vec::new();
    };
    let mut seen = std::collections::HashSet::new();
    let mut out = Vec::new();
    for p in list {
        let name: String = field(p, "DisplayName")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .chars()
            .filter(|c| !c.is_control() && !matches!(c, '<' | '>' | ';' | ','))
            .take(MAX_NAME)
            .collect();
        for key in ["ScoredEmailAddresses", "EmailAddresses"] {
            let Some(addrs) = field(p, key).and_then(Value::as_array) else {
                continue;
            };
            for a in addrs {
                let Some(addr) = field(a, "Address").and_then(Value::as_str) else {
                    continue;
                };
                let Some(addr) = crate::compose::bare_address(addr) else {
                    continue;
                };
                if !seen.insert(addr.to_ascii_lowercase()) {
                    continue;
                }
                let name = name.trim();
                out.push(if name.is_empty() || name.eq_ignore_ascii_case(addr) {
                    addr.to_owned()
                } else {
                    outlook_core::address_line(name, addr)
                });
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn people_and_contacts_parse() {
        let v = json!({"value": [
            {"DisplayName": "Ann <x>", "ScoredEmailAddresses": [{"Address": "ann@x.com"}]},
            {"DisplayName": "Bob", "EmailAddresses": [{"Address": "bob@x.com"}, {"Address": "not an address"}]},
            {"DisplayName": "Ann again", "EmailAddresses": [{"Address": "ANN@x.com"}]}
        ]});
        assert_eq!(
            parse_people(&v),
            vec!["Ann x <ann@x.com>", "Bob <bob@x.com>"]
        );
    }

    #[test]
    fn query_has_no_syntax() {
        assert_eq!(clean_query(" o'brien\") or 1=1 "), "o'brien or 11");
    }
}
