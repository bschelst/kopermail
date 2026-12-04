// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! How far the upload of a file to a draft is, for the progress bar on its chip.
//! Keyed by file name and size (what the compose window knows of a file), kept only
//! while the upload goes on.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

type Key = (String, u64);

fn table() -> &'static Mutex<HashMap<Key, u64>> {
    static T: OnceLock<Mutex<HashMap<Key, u64>>> = OnceLock::new();
    T.get_or_init(|| Mutex::new(HashMap::new()))
}

/// `done` bytes of the file are on the server now.
pub fn report(name: &str, size: u64, done: u64) {
    if let Ok(mut t) = table().lock() {
        t.insert((name.to_owned(), size), done.min(size));
    }
}

/// The upload ended (well or not): no bar anymore.
pub fn finish(name: &str, size: u64) {
    if let Ok(mut t) = table().lock() {
        t.remove(&(name.to_owned(), size));
    }
}

/// Bytes sent of a file in flight, None when it is not going up now.
pub fn sent(name: &str, size: u64) -> Option<u64> {
    table().lock().ok()?.get(&(name.to_owned(), size)).copied()
}

/// Any file going up now.
pub fn busy() -> bool {
    table().lock().is_ok_and(|t| !t.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_in_flight_and_done() {
        report("plan-x1.pdf", 100, 40);
        assert_eq!(sent("plan-x1.pdf", 100), Some(40));
        // more than the file is held in
        report("plan-x1.pdf", 100, 400);
        assert_eq!(sent("plan-x1.pdf", 100), Some(100));
        assert_eq!(sent("plan-x1.pdf", 99), None);
        finish("plan-x1.pdf", 100);
        assert_eq!(sent("plan-x1.pdf", 100), None);
    }
}
