// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Bookkeeping of the baked previews in the editor. Only one job per picture runs at a
//! time: dragging the window edge asks a new size every frame, those wishes wait and only
//! the last one is baked when the running job is done.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};

use richtext::ImageFx;

/// picture id, format and the size it is shown at
pub(crate) type BakeKey = (String, ImageFx, u32, u32);
/// baked previews kept, busy and failed ones count too
pub(crate) const MAX_BAKED: usize = 48;

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Bake<T> {
    Busy,
    Done(T),
    /// could not be drawn, the plain picture shows and it is not tried again
    Failed,
}

pub(crate) struct BakeCache<T> {
    map: HashMap<BakeKey, (u64, Bake<T>)>,
    /// counts up, the lowest goes first when the map is full
    stamp: u64,
    /// pictures with a job running
    running: HashSet<String>,
    /// the last size asked per picture while its job ran
    wanted: HashMap<String, BakeKey>,
    /// asked for by the paints since the last `begin`
    seen: RefCell<HashSet<BakeKey>>,
    /// in sight at the last `begin`, these are not thrown out for an other one
    visible: HashSet<BakeKey>,
    /// no room for these now: all that is kept is in sight too
    refused: HashSet<BakeKey>,
    refused_before: HashSet<BakeKey>,
    /// jobs started, for the log
    pub(crate) jobs: u64,
}

impl<T> Default for BakeCache<T> {
    fn default() -> Self {
        Self {
            map: HashMap::new(),
            stamp: 0,
            running: HashSet::new(),
            wanted: HashMap::new(),
            seen: RefCell::default(),
            visible: HashSet::new(),
            refused: HashSet::new(),
            refused_before: HashSet::new(),
            jobs: 0,
        }
    }
}

impl<T: Clone> BakeCache<T> {
    pub(crate) fn get(&self, key: &BakeKey) -> Option<Bake<T>> {
        let mut seen = self.seen.borrow_mut();
        if !seen.contains(key) {
            seen.insert(key.clone());
        }
        drop(seen);
        self.map.get(key).map(|(_, b)| b.clone())
    }

    /// Any finished bake of this picture with this format, at another size. Shown
    /// scaled while the right size is still busy, so a resize does not flash.
    pub(crate) fn other_size(&self, key: &BakeKey) -> Option<T> {
        self.map
            .iter()
            .filter(|(k, _)| k.0 == key.0 && k.1 == key.1)
            .filter_map(|(_, (s, b))| match b {
                Bake::Done(t) => Some((*s, t)),
                _ => None,
            })
            .max_by_key(|(s, _)| *s)
            .map(|(_, t)| t.clone())
    }
}

impl<T> BakeCache<T> {
    #[cfg(test)]
    pub(crate) fn len(&self) -> usize {
        self.map.len()
    }

    /// A paint is done and wants pictures: what it asked for is what is in sight.
    pub(crate) fn begin(&mut self) {
        self.visible = self.seen.take();
        self.refused.clear();
    }

    /// After the `want`s of a paint. True when one more paint is needed: more then one
    /// paint can be in `seen`, so a refusal only counts when the next one says the same.
    /// After that the document rests, the ones without room show plain.
    pub(crate) fn look_again(&mut self) -> bool {
        let refused = std::mem::take(&mut self.refused);
        let again = !refused.is_empty() && refused != self.refused_before;
        self.refused_before = refused;
        again
    }

    /// the oldest one that is not in sight
    fn oldest_unseen(&self) -> Option<BakeKey> {
        self.map
            .iter()
            .filter(|(k, _)| !self.visible.contains(*k))
            .min_by_key(|(_, (s, _))| *s)
            .map(|(k, _)| k.clone())
    }

    fn put(&mut self, key: BakeKey, b: Bake<T>) {
        self.stamp += 1;
        self.map.insert(key.clone(), (self.stamp, b));
        while self.map.len() > MAX_BAKED {
            // all in sight: the new one has no place
            let old = self.oldest_unseen().unwrap_or_else(|| key.clone());
            // a busy one that goes is no problem: its picture stays in `running`, so no
            // second job starts, and the result comes back in when it is done
            self.map.remove(&old);
        }
    }

    /// The editor wants this one. True when a job for it has to start now.
    pub(crate) fn want(&mut self, key: BakeKey) -> bool {
        if self.map.contains_key(&key) {
            return false;
        }
        if self.running.contains(&key.0) {
            self.wanted.insert(key.0.clone(), key);
            return false;
        }
        // full with pictures in sight: throwing one out only makes it asked again at the
        // next paint, that went round for ever
        if self.map.len() >= MAX_BAKED && self.oldest_unseen().is_none() {
            self.refused.insert(key);
            return false;
        }
        self.running.insert(key.0.clone());
        self.put(key, Bake::Busy);
        self.jobs += 1;
        true
    }

    /// A job is done, None when it failed. Gives the next key to bake for that picture,
    /// the last size that was asked meanwhile.
    pub(crate) fn finish(&mut self, key: BakeKey, out: Option<T>) -> Option<BakeKey> {
        let cid = key.0.clone();
        self.put(key, out.map_or(Bake::Failed, Bake::Done));
        self.running.remove(&cid);
        let next = self.wanted.remove(&cid)?;
        self.want(next.clone()).then_some(next)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(cid: &str, w: u32) -> BakeKey {
        let fx = ImageFx {
            shadow: true,
            ..ImageFx::default()
        };
        (cid.into(), fx, w, w / 2)
    }

    #[test]
    fn one_job_per_picture_and_only_the_last_size() {
        let mut c: BakeCache<u32> = BakeCache::default();
        assert!(c.want(key("a", 100)));
        // the window edge is dragged: many sizes, no new jobs
        for w in 101..140 {
            assert!(!c.want(key("a", w)));
        }
        // another picture has its own job
        assert!(c.want(key("b", 100)));
        assert_eq!(c.jobs, 2);
        assert_eq!(c.get(&key("a", 100)), Some(Bake::Busy));
        // done: only the last size goes next
        assert_eq!(c.finish(key("a", 100), Some(1)), Some(key("a", 139)));
        assert_eq!(c.jobs, 3);
        assert_eq!(c.other_size(&key("a", 139)), Some(1));
        assert_eq!(c.finish(key("a", 139), Some(2)), None);
        assert_eq!(c.get(&key("a", 139)), Some(Bake::Done(2)));
    }

    #[test]
    fn failure_is_kept_and_not_tried_again() {
        let mut c: BakeCache<u32> = BakeCache::default();
        assert!(c.want(key("a", 10)));
        assert_eq!(c.finish(key("a", 10), None), None);
        assert_eq!(c.get(&key("a", 10)), Some(Bake::Failed));
        assert!(!c.want(key("a", 10)));
        assert_eq!(c.jobs, 1);
        assert_eq!(c.other_size(&key("a", 20)), None);
    }

    #[test]
    fn the_map_stays_bounded() {
        let mut c: BakeCache<u32> = BakeCache::default();
        // many pictures busy at once, then all done: never more than the max
        for i in 0..200 {
            assert!(c.want(key(&format!("p{i}"), 50)));
            assert!(c.len() <= MAX_BAKED);
        }
        for i in 0..200 {
            c.finish(key(&format!("p{i}"), 50), (i % 3 != 0).then_some(i));
            assert!(c.len() <= MAX_BAKED);
        }
        // the newest stay
        assert_eq!(c.get(&key("p199", 50)), Some(Bake::Done(199)));
        assert_eq!(c.get(&key("p0", 50)), None);
    }

    /// one paint of these keys, gives the jobs it starts and if it asks a new paint
    fn paint(c: &mut BakeCache<u32>, keys: &[BakeKey]) -> (Vec<BakeKey>, bool) {
        let missing: Vec<BakeKey> = keys.iter().filter(|k| c.get(k).is_none()).cloned().collect();
        if missing.is_empty() {
            return (Vec::new(), false);
        }
        c.begin();
        let jobs = missing.into_iter().filter(|k| c.want(k.clone())).collect();
        (jobs, c.look_again())
    }

    /// paints until nothing happens anymore, the count of paints
    fn settle(c: &mut BakeCache<u32>, keys: &[BakeKey]) -> usize {
        for n in 1..500 {
            let (mut jobs, again) = paint(c, keys);
            if jobs.is_empty() && !again {
                return n;
            }
            while let Some(k) = jobs.pop() {
                jobs.extend(c.finish(k, Some(1)));
                assert!(c.len() <= MAX_BAKED);
            }
        }
        panic!("the document never rests");
    }

    #[test]
    fn more_in_sight_than_fits_comes_to_rest() {
        let mut c: BakeCache<u32> = BakeCache::default();
        let all: Vec<BakeKey> = (0..100).map(|i| key(&format!("p{i}"), 50)).collect();
        settle(&mut c, &all[..60]);
        assert_eq!(c.jobs, MAX_BAKED as u64);
        // nothing changed: no new work
        settle(&mut c, &all[..60]);
        assert_eq!(c.jobs, MAX_BAKED as u64);
        // scrolled away, those come in the place of the ones out of sight, and back again
        settle(&mut c, &all[60..100]);
        assert!(all[60..100].iter().all(|k| c.get(k) == Some(Bake::Done(1))));
        settle(&mut c, &all[..40]);
        assert!(all[..40].iter().all(|k| c.get(k) == Some(Bake::Done(1))));
    }

    #[test]
    fn many_formats_of_one_picture_come_to_rest() {
        let mut c: BakeCache<u32> = BakeCache::default();
        let all: Vec<BakeKey> = (0..60).map(|i| key("a", 50 + i)).collect();
        settle(&mut c, &all);
        assert_eq!(c.len(), MAX_BAKED);
        assert_eq!(c.jobs, MAX_BAKED as u64);
    }
}
