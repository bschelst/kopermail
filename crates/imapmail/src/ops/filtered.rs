// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! A page of a folder with a filter: the server searches wide, a small part of every
//! hit says if it really fits, and only the mails of the page come with their text.

use anyhow::Result;
use futures_util::TryStreamExt as _;
use serde_json::{Value, json};

use super::{Imap, LIST_PART, flags_of};
use crate::conn::Session;
use crate::convert;
use crate::filter::{ListFilter, received};
use crate::ids::{self, MsgRef};

/// enough to check a filter: who, when, read or not
const CHECK_PART: &str = "(UID FLAGS INTERNALDATE BODY.PEEK[HEADER.FIELDS (DATE FROM)])";
/// hits looked at in one go, the last ones of the folder first. More only when the page is
/// not full yet
const MAX_LOOK: usize = 5000;
/// uids in one FETCH, a server has a limit on the length of a line
const UIDS_A_TIME: usize = 500;
/// days back that are tried first when a folder has too many hits before a time
const WINDOWS: [i64; 3] = [31, 366, 3660];

/// Where the mails of an answer are.
struct Place {
    name: String,
    folder_id: String,
    validity: u32,
}

async fn rows(s: &mut Session, uids: &[u32], part: &str, at: &Place) -> Result<Vec<(u32, Value)>> {
    let mut out = Vec::with_capacity(uids.len());
    for some in uids.chunks(UIDS_A_TIME) {
        let set = some.iter().map(u32::to_string).collect::<Vec<_>>().join(",");
        let fetched: Vec<_> = s.uid_fetch(set, part).await?.try_collect().await?;
        out.extend(fetched.iter().filter_map(|f| {
            let uid = f.uid?;
            // a server may tell of new flags in between, that is no mail of the list
            let head = f.header()?;
            let ts = f.internal_date().map(|d| d.timestamp()).unwrap_or(0);
            let mut raw = head.to_vec();
            raw.extend_from_slice(f.text().unwrap_or_default());
            let id = ids::message_id(&MsgRef { mailbox: at.name.clone(), validity: at.validity, uid });
            Some((uid, convert::summary(&id, &at.folder_id, &raw, &flags_of(f), ts, f.size)))
        }));
    }
    Ok(out)
}

/// The filters to try in turn: a page that is full in a short time needs no more. Old
/// mail that was moved in later has high uids, so "the last ones" are not the newest.
fn narrower(f: &ListFilter) -> Vec<ListFilter> {
    let (Some(before), None) = (f.before, f.since) else {
        return Vec::new();
    };
    WINDOWS
        .iter()
        .map(|d| ListFilter { since: Some(before.saturating_sub(d * 86_400)), ..f.clone() })
        .collect()
}

/// The hits of the server that really fit, newest first, and if some were not looked at.
/// Goes on until there are `want` or every hit was seen.
async fn fitting(
    s: &mut Session,
    f: &ListFilter,
    want: usize,
    at: &Place,
) -> Result<(Vec<(u32, Value)>, bool)> {
    let mut uids: Vec<u32> = super::search::uid_search(s, f.keys()).await?.into_iter().collect();
    uids.sort_unstable_by(|a, b| b.cmp(a));
    let mut fit = Vec::new();
    let mut looked = 0;
    for some in uids.chunks(MAX_LOOK) {
        let got = rows(s, some, CHECK_PART, at).await?;
        fit.extend(got.into_iter().filter(|(_, v)| f.matches(v)));
        looked += some.len();
        if fit.len() >= want {
            break;
        }
    }
    newest_first(&mut fit);
    Ok((fit, looked < uids.len()))
}

fn newest_first(rows: &mut [(u32, Value)]) {
    rows.sort_by_key(|(uid, v)| std::cmp::Reverse((received(v).unwrap_or(0), *uid)));
}

impl Imap {
    pub(super) async fn messages_where(
        &mut self,
        folder: &str,
        filter: &ListFilter,
        top: u32,
        skip: u32,
    ) -> Result<Value> {
        let name = self.mailbox(folder).await?;
        let s = self.session().await?;
        let mb = s.select(&name).await?;
        let at = Place {
            folder_id: ids::folder_id(&name),
            validity: mb.uid_validity.unwrap_or(0),
            name,
        };
        let want = skip.saturating_add(top) as usize;
        let mut fit = None;
        // only a big folder pays for the extra searches
        let steps = if mb.exists as usize > MAX_LOOK { narrower(filter) } else { Vec::new() };
        for f in &steps {
            let (some, cut) = fitting(s, f, want, &at).await?;
            if !cut && some.len() >= want {
                fit = Some(some);
                break;
            }
        }
        let fit = match fit {
            Some(f) => f,
            None => fitting(s, filter, want, &at).await?.0,
        };
        let page: Vec<u32> =
            fit.iter().skip(skip as usize).take(top as usize).map(|(uid, _)| *uid).collect();
        let mut out = rows(s, &page, LIST_PART, &at).await?;
        // read on an other device in the meantime
        out.retain(|(_, v)| filter.matches(v));
        newest_first(&mut out);
        Ok(json!({"value": out.into_iter().map(|(_, v)| v).collect::<Vec<_>>()}))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_an_open_time_is_tried_in_steps() {
        let f = ListFilter { before: Some(1_800_000_000), ..Default::default() };
        let steps = narrower(&f);
        assert_eq!(steps.len(), WINDOWS.len());
        assert_eq!(steps[0].since, Some(1_800_000_000 - 31 * 86_400));
        assert!(steps.iter().all(|s| s.before == f.before));
        assert!(narrower(&ListFilter { since: Some(1), ..f }).is_empty());
        assert!(narrower(&ListFilter { unread: true, ..Default::default() }).is_empty());
    }
}
