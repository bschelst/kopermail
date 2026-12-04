// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Bookkeeping of the baked previews in the editor. Only one job per picture runs at a
//! time: dragging the window edge asks a new size every frame, those wishes wait and only
//! the last one is baked when the running job is done.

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
            jobs: 0,
        }
    }
}

impl<T: Clone> BakeCache<T> {
    pub(crate) fn get(&self, key: &BakeKey) -> Option<Bake<T>> {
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

    fn put(&mut self, key: BakeKey, b: Bake<T>) {
        self.stamp += 1;
        self.map.insert(key, (self.stamp, b));
        while self.map.len() > MAX_BAKED {
            let Some(old) = self
                .map
                .iter()
                .min_by_key(|(_, (s, _))| *s)
                .map(|(k, _)| k.clone())
            else {
                break;
            };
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
}
