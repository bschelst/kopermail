// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! What the directory knows of a person for the hover card: the profile and the out
//! of office, per address. Asked once, kept a while. Only for work accounts, like the
//! people card of teams and outlook.

use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

use gpui::Context;
use session::SessionHandle;

use crate::compose::contact_card::{CardInfo, merge_org};
use crate::state::Shell;

/// how long a answer of the directory is good
const TTL: Duration = Duration::from_secs(30 * 60);
/// a empty answer (the session was still starting, a error) is asked again sooner
const EMPTY_TTL: Duration = Duration::from_secs(60);
/// most persons kept, the oldest goes first
const CAP: usize = 500;
/// out of office text on the card, in chars
const AWAY_CHARS: usize = 200;
/// a out of office message longer then this is not parsed
const AWAY_INPUT_CHARS: usize = 20_000;
/// one field of the directory, in chars
const FIELD_CHARS: usize = 200;
const MAX_PHONES: usize = 8;
/// presence changes quick: older then this is asked again when the card opens
const PRESENCE_TTL: Duration = Duration::from_secs(2 * 60);

/// The out of office of a person, plain text and cut short.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Away {
    pub text: String,
    /// unix seconds, None when it has no end
    pub until: Option<i64>,
}

#[derive(Debug, Clone)]
pub(crate) struct DirCard {
    pub info: CardInfo,
    pub away: Option<Away>,
    /// the entra object id, presence needs it
    aad: Option<String>,
    pub presence: Option<mail::presence::Presence>,
    presence_at: Option<Instant>,
    at: Instant,
    /// the directory gave nothing, it is asked again after EMPTY_TTL
    empty: bool,
}

/// The answers by lowercase address, and the addresses asked right now.
#[derive(Default)]
pub(crate) struct DirCache {
    cards: HashMap<String, DirCard>,
    asking: HashSet<String>,
}

fn key_of(addr: &str) -> String {
    addr.trim().to_ascii_lowercase()
}

fn fresh(c: &DirCard, now: Instant) -> bool {
    now.saturating_duration_since(c.at) < if c.empty { EMPTY_TTL } else { TTL }
}

impl DirCache {
    /// The answer for the address when it is not too old.
    pub(crate) fn get(&self, addr: &str, now: Instant) -> Option<&DirCard> {
        self.cards.get(&key_of(addr)).filter(|c| fresh(c, now))
    }

    /// The directory is being asked for this address right now.
    pub(crate) fn is_asking(&self, addr: &str) -> bool {
        self.asking.contains(&key_of(addr))
    }

    /// True when the address must be asked now, it counts as asking from then on.
    pub(crate) fn start(&mut self, addr: &str, now: Instant) -> bool {
        let key = key_of(addr);
        if key.is_empty() || self.asking.contains(&key) || self.get(&key, now).is_some() {
            return false;
        }
        // never a endless list of open questions
        if self.asking.len() >= CAP {
            return false;
        }
        self.asking.insert(key);
        true
    }

    /// The answer came (also a empty one, so a failing address is not asked again and again).
    pub(crate) fn done(&mut self, addr: &str, info: CardInfo, away: Option<Away>, found: bool, now: Instant) {
        let key = key_of(addr);
        self.asking.remove(&key);
        self.cards.retain(|_, c| fresh(c, now));
        while self.cards.len() >= CAP && !self.cards.contains_key(&key) {
            let oldest = self.cards.iter().min_by_key(|(_, c)| c.at).map(|(k, _)| k.clone());
            match oldest {
                Some(k) => {
                    self.cards.remove(&k);
                }
                None => break,
            }
        }
        let empty = !found && away.is_none();
        self.cards.insert(key, DirCard { info, away, aad: None, presence: None, presence_at: None, at: now, empty });
    }

    /// The object id and the presence of a address that has a answer already.
    pub(crate) fn set_presence(
        &mut self,
        addr: &str,
        aad: Option<String>,
        presence: Option<mail::presence::Presence>,
        now: Instant,
    ) {
        self.asking.remove(&format!("p:{}", key_of(addr)));
        if let Some(c) = self.cards.get_mut(&key_of(addr)) {
            if aad.is_some() {
                c.aad = aad;
            }
            c.presence = presence;
            c.presence_at = Some(now);
        }
    }

    /// The object id when the presence of a known address must be asked again (once).
    fn presence_due(&mut self, addr: &str, now: Instant) -> Option<String> {
        let c = self.get(addr, now)?;
        let stale = c.presence_at.is_none_or(|t| now.saturating_duration_since(t) >= PRESENCE_TTL);
        let aad = c.aad.clone().filter(|_| stale)?;
        self.asking.insert(format!("p:{}", key_of(addr))).then_some(aad)
    }

    #[cfg(test)]
    fn len(&self) -> usize {
        self.cards.len()
    }
}

/// The contact first: the directory only fills what is empty.
pub(crate) fn fill_empty(mut info: CardInfo, dir: &CardInfo) -> CardInfo {
    fn fill(mine: &mut String, theirs: &str) {
        if mine.trim().is_empty() && !theirs.trim().is_empty() {
            *mine = theirs.trim().to_owned();
        }
    }
    fill(&mut info.title, &dir.title);
    fill(&mut info.department, &dir.department);
    fill(&mut info.company, &dir.company);
    fill(&mut info.office, &dir.office);
    fill(&mut info.location, &dir.location);
    for ph in &dir.phones {
        if !info.phones.contains(ph) {
            info.phones.push(ph.clone());
        }
    }
    if info.manager.is_none() {
        info.manager = dir.manager.clone();
    }
    info
}

fn cut(s: &str, n: usize) -> String {
    s.trim().chars().take(n).collect()
}

/// The server data is not trusted: every field gets a length limit.
fn capped(i: CardInfo) -> CardInfo {
    CardInfo {
        title: cut(&i.title, FIELD_CHARS),
        department: cut(&i.department, FIELD_CHARS),
        company: cut(&i.company, FIELD_CHARS),
        office: cut(&i.office, FIELD_CHARS),
        location: cut(&i.location, FIELD_CHARS),
        phones: i.phones.iter().take(MAX_PHONES).map(|p| cut(p, FIELD_CHARS)).collect(),
        manager: i.manager.map(|(n, a)| (cut(&n, FIELD_CHARS), cut(&a, FIELD_CHARS))),
    }
}

/// Plain text of the message on one line, cut on AWAY_CHARS with a ellipsis.
fn away_text(message: &str) -> String {
    let short: String = message.chars().take(AWAY_INPUT_CHARS).collect();
    let plain = if short.contains('<') { mail::format::html_to_text(&short) } else { short };
    let line = plain.split_whitespace().collect::<Vec<_>>().join(" ");
    if line.chars().count() > AWAY_CHARS {
        let mut s: String = line.chars().take(AWAY_CHARS).collect();
        s.push('…');
        s
    } else {
        line
    }
}

fn away_of(o: mail::mailtips::OutOfOffice) -> Away {
    Away { text: away_text(&o.message), until: o.until }
}

/// The teams presence, None when loki does not answer (no work account, proxy).
async fn presence_of(h: &SessionHandle, who: &str, aad: &str) -> Option<mail::presence::Presence> {
    match mail::presence::presence(h, who, aad).await {
        Ok(p) => Some(p),
        Err(e) => {
            tracing::info!("hover card presence: {e:#}");
            None
        }
    }
}

/// The profile, the out of office and the object id of one address, nothing what failed.
async fn lookup(h: &SessionHandle, who: &str) -> (CardInfo, Option<Away>, Option<String>) {
    let (info, aad) = match mail::org::chain(h, Some(who)).await {
        Ok(v) if v.person.address.eq_ignore_ascii_case(who) => {
            let id = Some(v.person.id.clone()).filter(|i| !i.is_empty());
            (capped(merge_org(CardInfo::default(), &v)), id)
        }
        Ok(_) => {
            tracing::info!("hover card directory: the answer was about an other person");
            (CardInfo::default(), None)
        }
        Err(e) => {
            // debug: the error can carry text of the server
            tracing::debug!("hover card directory: {e:#}");
            (CardInfo::default(), None)
        }
    };
    let away = match mail::mailtips::out_of_office(h, &[who.to_owned()]).await {
        Ok(list) => list
            .into_iter()
            .find(|(a, _)| a.eq_ignore_ascii_case(who))
            .and_then(|(_, o)| o)
            .map(away_of),
        Err(e) => {
            tracing::debug!("hover card out of office: {e:#}");
            None
        }
    };
    (info, away, aad)
}

impl Shell {
    /// The active account is a work one and it is no demo.
    fn dir_allowed(&self) -> bool {
        !self.demo && matches!(self.kind_of(&self.active_id), settings::AccountKind::Microsoft)
    }

    /// The teams dots are wanted: the setting is on and it is a work account.
    pub(crate) fn presence_on(&self) -> bool {
        self.settings.general.show_presence && self.dir_allowed()
    }

    /// The teams status of an address when it is known and the dots are on.
    pub(crate) fn presence_of(&self, addr: &str) -> Option<&mail::presence::Presence> {
        self.presence_on().then(|| self.dir_card(addr)?.presence.as_ref()).flatten()
    }

    /// Your own status for the avatar at the top: asked like a colleague, then again
    /// every few minutes while the app runs.
    pub(crate) fn want_own_presence(&mut self, cx: &mut Context<Self>) {
        if !self.presence_on() || self.own_presence_timer {
            return;
        }
        let Some(addr) = self.account.as_ref().map(|(_, a)| a.clone()) else {
            return;
        };
        self.own_presence_timer = true;
        self.want_dir_card(&addr, cx);
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(PRESENCE_TTL).await;
            let _ = this.update(cx, |s, cx| {
                s.own_presence_timer = false;
                s.want_own_presence(cx);
            });
        })
        .detach();
    }

    /// What the directory said of the address, only for a work account.
    pub(crate) fn dir_card(&self, addr: &str) -> Option<&DirCard> {
        if !self.dir_allowed() {
            return None;
        }
        self.dir_cards.get(addr, Instant::now())
    }

    /// Ask the directory and the out of office of the address in the background, once.
    pub(crate) fn want_dir_card(&mut self, addr: &str, cx: &mut Context<Self>) {
        if !self.dir_allowed() || mail::bare_address(addr).is_none() {
            return;
        }
        let Some(h) = self.handle.clone() else {
            return;
        };
        let who = addr.trim().to_owned();
        // the photo of the person self, like the reading pane asks it
        self.want_photos([who.as_str()], cx);
        let with_presence = self.presence_on();
        if let Some(aad) = self.dir_cards.presence_due(&who, Instant::now()).filter(|_| with_presence) {
            self.refresh_presence(h, who, aad, cx);
            return;
        }
        if !self.dir_cards.start(&who, Instant::now()) {
            return;
        }
        let w = who.clone();
        let generation = self.account_gen;
        let task = self.rt.spawn(async move {
            let (info, away, aad) = lookup(&h, &w).await;
            let presence = match &aad {
                Some(id) if with_presence => presence_of(&h, &w, id).await,
                _ => None,
            };
            (info, away, aad, presence)
        });
        cx.spawn(async move |this, cx| {
            let (info, away, aad, presence) = task.await.unwrap_or_else(|e| {
                tracing::debug!("hover card lookup crashed: {e}");
                (CardInfo::default(), None, None, None)
            });
            let boss = info.manager.as_ref().map(|(_, a)| a.clone());
            let _ = this.update(cx, |s, cx| {
                // an other account meanwhile: the answer is of the old tenant
                if s.account_gen != generation {
                    return;
                }
                let now = Instant::now();
                s.dir_cards.done(&who, info, away, aad.is_some(), now);
                s.dir_cards.set_presence(&who, aad, presence, now);
                // the photo of the manager for the Organisation part
                if let Some(b) = boss {
                    s.want_photos([b.as_str()], cx);
                }
                cx.notify();
            });
        })
        .detach();
    }
}

impl Shell {
    /// Only the presence again, the rest of the card is still fresh.
    fn refresh_presence(&mut self, h: SessionHandle, who: String, aad: String, cx: &mut Context<Self>) {
        let w = who.clone();
        let generation = self.account_gen;
        let task = self.rt.spawn(async move { presence_of(&h, &w, &aad).await });
        cx.spawn(async move |this, cx| {
            let presence = task.await.ok().flatten();
            let _ = this.update(cx, |s, cx| {
                if s.account_gen != generation {
                    return;
                }
                s.dir_cards.set_presence(&who, None, presence, Instant::now());
                cx.notify();
            });
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn info(title: &str) -> CardInfo {
        CardInfo { title: title.into(), ..Default::default() }
    }

    #[test]
    fn a_empty_answer_is_asked_again_soon() {
        let mut c = DirCache::default();
        let t0 = Instant::now();
        assert!(c.start("bob@example.com", t0));
        c.done("bob@example.com", info(""), None, false, t0);
        assert!(!c.start("bob@example.com", t0 + Duration::from_secs(10)));
        assert!(c.start("bob@example.com", t0 + EMPTY_TTL + Duration::from_secs(1)));
    }

    #[test]
    fn asks_once_and_keeps_until_ttl() {
        let mut c = DirCache::default();
        let t0 = Instant::now();
        assert!(c.start("Ann@Example.com", t0));
        // same address in other case: already asking
        assert!(!c.start("ann@example.com", t0));
        c.done("ann@example.com", info("Lead"), None, true, t0);
        assert_eq!(c.get("ANN@example.com", t0).map(|d| d.info.title.as_str()), Some("Lead"));
        assert!(!c.start("ann@example.com", t0 + Duration::from_secs(60)));
        // too old: gone and asked again
        let late = t0 + TTL + Duration::from_secs(1);
        assert!(c.get("ann@example.com", late).is_none());
        assert!(c.start("ann@example.com", late));
    }

    #[test]
    fn cap_drops_the_oldest() {
        let mut c = DirCache::default();
        let t0 = Instant::now();
        for i in 0..CAP {
            c.done(&format!("p{i}@example.com"), info(""), None, true, t0 + Duration::from_millis(i as u64));
        }
        assert_eq!(c.len(), CAP);
        let now = t0 + Duration::from_secs(1);
        c.done("new@example.com", info(""), None, true, now);
        assert_eq!(c.len(), CAP);
        assert!(c.get("p0@example.com", now).is_none());
        assert!(c.get("p1@example.com", now).is_some());
        assert!(c.get("new@example.com", now).is_some());
    }

    #[test]
    fn contact_wins_over_directory() {
        let mine = CardInfo { title: "Mine".into(), phones: vec!["1".into()], ..Default::default() };
        let dir = CardInfo {
            title: "Theirs".into(),
            department: "Sales".into(),
            phones: vec!["1".into(), "2".into()],
            ..Default::default()
        };
        let out = fill_empty(mine, &dir);
        assert_eq!(out.title, "Mine");
        assert_eq!(out.department, "Sales");
        assert_eq!(out.phones, vec!["1".to_owned(), "2".to_owned()]);
    }

    #[test]
    fn away_text_is_plain_and_short() {
        assert_eq!(away_text("  On holiday\n  back monday "), "On holiday back monday");
        let long = "x".repeat(500);
        assert_eq!(away_text(&long).chars().count(), AWAY_CHARS + 1);
    }
}
