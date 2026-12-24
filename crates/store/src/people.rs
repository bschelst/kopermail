// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Addresses to suggest, from the mails that are in the cache.

use super::*;

/// "Name <address>" or a bare address split, the address lower case
fn split_recipient(line: &str) -> (&str, String) {
    match line.rsplit_once('<') {
        Some((name, rest)) if rest.ends_with('>') => (
            name.trim(),
            rest.trim_end_matches('>').trim().to_ascii_lowercase(),
        ),
        _ => ("", line.trim().to_ascii_lowercase()),
    }
}

/// the address of a suggestion line, so one person comes only once
fn suggestion_key(line: &str) -> String {
    split_recipient(line).1
}

/// same rule as the senders: the address starts with it, or a word of the name does
fn recipient_fits(line: &str, prefix: &str) -> bool {
    let (name, addr) = split_recipient(line);
    let p = prefix.to_lowercase();
    if !addr.contains('@') {
        return false;
    }
    addr.starts_with(&p)
        || name
            .to_lowercase()
            .split_whitespace()
            .any(|w| w.starts_with(&p))
        || name.to_lowercase().starts_with(&p)
}

impl Store {
    /// "Name <address>" of people seen before, for the To/Cc/Bcc suggestions.
    pub fn suggest_addresses(&self, prefix: &str, limit: u32) -> Result<Vec<String>> {
        let prefix = prefix.trim();
        if prefix.is_empty() {
            return Ok(Vec::new());
        }
        let limit = limit.clamp(1, MAX_SUGGESTIONS);
        // who you wrote to first, like outlook. Before only senders came from the
        // cache, someone you only mailed was only found by the server, and that one
        // came late or not at all
        let mut out = self.sent_to_matches(prefix, limit)?;
        let mut seen: std::collections::HashSet<String> =
            out.iter().map(|l| suggestion_key(l)).collect();
        for l in self.sender_matches(prefix, limit)? {
            if out.len() >= limit as usize {
                break;
            }
            if seen.insert(suggestion_key(&l)) {
                out.push(l);
            }
        }
        Ok(out)
    }

    /// The To people of the Sent Items (rank 2 of the sync) that fit the typed part,
    /// newest mail first.
    fn sent_to_matches(&self, prefix: &str, limit: u32) -> Result<Vec<String>> {
        let any = format!("%{}%", like_escape(prefix));
        let mut st = self.conn.prepare(
            "SELECT recipients FROM messages
             WHERE folder_id IN (SELECT id FROM folders WHERE rank = 2)
               AND recipients LIKE ?1 ESCAPE '\\'
             ORDER BY received DESC LIMIT 200",
        )?;
        let rows = st.query_map(params![any], |r| r.get::<_, String>(0))?;
        let mut seen = std::collections::HashSet::new();
        let mut out = Vec::new();
        for line in rows {
            for one in line?.split("; ") {
                let one = one.trim();
                if !recipient_fits(one, prefix) || !seen.insert(suggestion_key(one)) {
                    continue;
                }
                out.push(one.to_owned());
                if out.len() >= limit as usize {
                    return Ok(out);
                }
            }
        }
        Ok(out)
    }

    fn sender_matches(&self, prefix: &str, limit: u32) -> Result<Vec<String>> {
        let escaped = like_escape(prefix);
        let starts = format!("{escaped}%");
        let words = format!("% {escaped}%");
        let mut st = self.conn.prepare(
            "SELECT sender, from_address, max(received) AS last FROM messages
             WHERE from_address <> '' AND (from_address LIKE ?1 ESCAPE '\\'
               OR sender LIKE ?1 ESCAPE '\\' OR sender LIKE ?2 ESCAPE '\\')
             GROUP BY lower(from_address) ORDER BY last DESC LIMIT ?3",
        )?;
        let rows = st.query_map(params![starts, words, limit], |r| {
            let name: String = r.get(0)?;
            let addr: String = r.get(1)?;
            Ok(if name.is_empty() || name.eq_ignore_ascii_case(&addr) {
                addr
            } else {
                outlook_core::address_line(&name, &addr)
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }
}
