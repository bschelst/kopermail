// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The learning junk filter: which words are in junk and which in good mail. The way of
//! Gary Robinson with the chi square of Fisher, like SpamBayes and Thunderbird have it.
//! It looks at the row of the list (sender, subject, start of the text), words are kept
//! as a number and never as text. Nothing leaves this computer.

use std::collections::{HashMap, HashSet};

use crate::MessageSummary;

/// under this many mails of each kind the filter says nothing
pub const MIN_LEARNED: u32 = 20;
/// from this score on it is junk. High on purpose: a good mail in Junk is worse then a
/// junk mail in the inbox
const JUNK_FROM: f64 = 0.95;
/// words of one mail at most
const MAX_WORDS: usize = 150;
/// the words that say the most, only these count
const MAX_CLUES: usize = 40;
/// with less clues then this it is a guess
const MIN_CLUES: usize = 5;
/// a word closer to the middle (0.5) than this says nothing
const MIN_STRENGTH: f64 = 0.1;
/// how heavy "I dont know this word" weighs against what was seen
const UNKNOWN_WEIGHT: f64 = 0.45;

/// fnv-1a: stable over versions and computers, the numbers are kept on disk
fn fnv(parts: &[&str]) -> u64 {
    let mut h = 0xcbf2_9ce4_8422_2325_u64;
    for p in parts {
        // a 0xff between the parts, that is no utf-8
        for b in p.bytes().chain([0xff]) {
            h = (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3);
        }
    }
    h
}

/// The same mail in an other folder has the same key, its id changes with a move on imap.
pub fn key(m: &MessageSummary) -> i64 {
    let address = m.from_address.trim().to_lowercase();
    fnv(&[&address, &m.subject, &m.received.to_string()]).cast_signed()
}

fn word(kind: &str, text: &str) -> u32 {
    let h = fnv(&[kind, text]);
    // both halves count
    ((h >> 32) ^ (h & 0xffff_ffff)) as u32
}

/// The words of a text, small letters, no numbers and no loose letters.
fn split(text: &str) -> impl Iterator<Item = String> + '_ {
    text.split(|c: char| !c.is_alphanumeric())
        .map(|w| w.chars().take(40).collect::<String>().to_lowercase())
        .filter(|w| w.chars().count() >= 3 && !w.chars().all(char::is_numeric))
}

/// What the filter sees of a mail, each word once.
pub fn words(m: &MessageSummary) -> Vec<u32> {
    let address = m.from_address.trim().to_lowercase();
    let domain = address.rsplit_once('@').map_or("", |(_, d)| d);
    let mut out = Vec::new();
    if !address.is_empty() {
        out.push(word("address", &address));
    }
    if !domain.is_empty() {
        out.push(word("domain", domain));
    }
    if m.sender_auth == crate::sender_auth::FAILED {
        out.push(word("sender", "failed"));
    }
    out.extend(split(&m.from).map(|w| word("name", &w)));
    out.extend(split(&m.subject).map(|w| word("subject", &w)));
    out.extend(split(&m.preview).map(|w| word("text", &w)));
    let mut seen = HashSet::new();
    out.retain(|w| seen.insert(*w));
    out.truncate(MAX_WORDS);
    out
}

/// In how many junk and good mails each word was.
#[derive(Debug, Default)]
pub struct Filter {
    junk: u32,
    good: u32,
    seen: HashMap<u32, (u32, u32)>,
}

impl Filter {
    pub fn learn(&mut self, words: &[u32], junk: bool) {
        if junk {
            self.junk += 1;
        } else {
            self.good += 1;
        }
        for w in words {
            let n = self.seen.entry(*w).or_default();
            if junk {
                n.0 += 1;
            } else {
                n.1 += 1;
            }
        }
    }

    /// Enough mails of both kinds?
    pub fn is_ready(&self) -> bool {
        self.junk >= MIN_LEARNED && self.good >= MIN_LEARNED
    }

    /// How much a word points to junk: 0 good, 1 junk. None for a word that says nothing.
    fn clue(&self, word: u32) -> Option<f64> {
        let (j, g) = *self.seen.get(&word)?;
        let in_junk = f64::from(j) / f64::from(self.junk.max(1));
        let in_good = f64::from(g) / f64::from(self.good.max(1));
        let n = f64::from(j + g);
        let raw = in_junk / (in_junk + in_good);
        let p = (UNKNOWN_WEIGHT * 0.5 + n * raw) / (UNKNOWN_WEIGHT + n);
        ((p - 0.5).abs() >= MIN_STRENGTH).then_some(p)
    }

    /// 0 good, 1 junk, None when it can not tell.
    fn score(&self, words: &[u32]) -> Option<f64> {
        if !self.is_ready() {
            return None;
        }
        let mut clues: Vec<f64> = words.iter().filter_map(|w| self.clue(*w)).collect();
        if clues.len() < MIN_CLUES {
            return None;
        }
        clues.sort_by(|a, b| (b - 0.5).abs().total_cmp(&(a - 0.5).abs()));
        clues.truncate(MAX_CLUES);
        let twice = 2 * clues.len();
        let junk = 1.0 - chi2(-2.0 * clues.iter().map(|p| (1.0 - p).ln()).sum::<f64>(), twice);
        let good = 1.0 - chi2(-2.0 * clues.iter().map(|p| p.ln()).sum::<f64>(), twice);
        Some((1.0 + junk - good) / 2.0)
    }

    pub fn is_junk(&self, words: &[u32]) -> bool {
        self.score(words).is_some_and(|s| s >= JUNK_FROM)
    }
}

/// The chance that chi square with `free` (even) degrees of freedom is over `x`.
fn chi2(x: f64, free: usize) -> f64 {
    let m = x / 2.0;
    let mut term = (-m).exp();
    let mut sum = term;
    for i in 1..free / 2 {
        term *= m / i as f64;
        sum += term;
    }
    sum.min(1.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mail(from: &str, subject: &str, text: &str) -> MessageSummary {
        MessageSummary {
            from_address: from.into(),
            subject: subject.into(),
            preview: text.into(),
            ..MessageSummary::default()
        }
    }

    fn pills(i: u32) -> MessageSummary {
        mail(&format!("x{i}@win{i}.example"), "You won a prize", "Claim your free prize money today, click here")
    }

    fn work(i: u32) -> MessageSummary {
        mail(&format!("col{i}@office.example"), "Meeting notes", "Here are the notes of our project meeting this week")
    }

    fn taught(n: u32) -> Filter {
        let mut f = Filter::default();
        for i in 0..n {
            f.learn(&words(&pills(i)), true);
            f.learn(&words(&work(i)), false);
        }
        f
    }

    #[test]
    fn it_knows_junk_from_good_mail() {
        let f = taught(MIN_LEARNED);
        assert!(f.is_junk(&words(&pills(900))));
        assert!(!f.is_junk(&words(&work(900))));
    }

    #[test]
    fn it_says_nothing_before_it_learned_enough() {
        let f = taught(MIN_LEARNED - 1);
        assert!(!f.is_ready());
        assert!(!f.is_junk(&words(&pills(900))));
    }

    #[test]
    fn a_mail_with_only_new_words_is_no_junk() {
        let f = taught(50);
        let m = mail("ann@home.example", "Zaterdag barbecue", "Breng jij de salade mee voor iedereen");
        assert!(!f.is_junk(&words(&m)));
        assert!(!f.is_junk(&[]));
    }

    #[test]
    fn a_mail_with_as_much_of_both_stays_in_the_inbox() {
        let f = taught(50);
        let m = mail("a@b.example", "You won a prize Meeting notes", "free prize money notes project meeting");
        assert!(!f.is_junk(&words(&m)));
    }

    #[test]
    fn many_junk_mails_do_not_make_an_unknown_word_junk() {
        let mut f = taught(MIN_LEARNED);
        for i in 0..1500 {
            f.learn(&words(&pills(i)), true);
        }
        assert!(!f.is_junk(&words(&work(900))));
        assert!(f.is_junk(&words(&pills(9000))));
    }

    #[test]
    fn the_key_stays_the_same_in_an_other_folder() {
        let a = MessageSummary { id: "inbox.1".into(), folder_id: "inbox".into(), received: 5, ..pills(1) };
        let b = MessageSummary { id: "junk.7".into(), folder_id: "junk".into(), is_read: true, ..a.clone() };
        assert_eq!(key(&a), key(&b));
        assert_ne!(key(&a), key(&MessageSummary { received: 6, ..a.clone() }));
        // on disk, may never change
        assert_eq!(fnv(&["a"]), 0x089b_c907_b544_c769);
        assert_ne!(fnv(&["ab", "c"]), fnv(&["a", "bc"]));
    }

    #[test]
    fn a_very_long_mail_is_cut_and_a_strange_one_is_no_problem() {
        let long: String = (0..5000).map(|i| format!("word{i} ")).collect();
        assert_eq!(words(&mail("a@b.example", "x", &long)).len(), MAX_WORDS);
        assert_eq!(words(&mail("", "", "\u{0} 12 345 é ..")), Vec::<u32>::new());
    }
}
