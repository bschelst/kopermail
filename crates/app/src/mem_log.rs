// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The memory of the app in the log, once at start and every half hour: RssAnon (what
//! the app really holds) and VmSwap. So a report of "it got big" has numbers. Linux
//! only, it reads /proc/self/status, elsewhere this does nothing.

#![cfg_attr(not(target_os = "linux"), allow(dead_code))]

/// minute ticks between two log lines
const EVERY_TICKS: u32 = 30;

/// Counts the minute ticks, says when it is time for a line.
#[derive(Default)]
pub struct MemBeat {
    ticks: u32,
}

impl MemBeat {
    /// True every EVERY_TICKS calls.
    pub fn tick(&mut self) -> bool {
        self.ticks = self.ticks.wrapping_add(1);
        self.ticks.is_multiple_of(EVERY_TICKS)
    }
}

/// RssAnon and VmSwap in KiB from the text of /proc/self/status. A field that is
/// missing (old kernel) is None.
pub fn parse_status(text: &str) -> (Option<u64>, Option<u64>) {
    let field = |name: &str| {
        text.lines().find_map(|l| {
            let rest = l.strip_prefix(name)?.strip_prefix(':')?;
            rest.split_whitespace().next()?.parse::<u64>().ok()
        })
    };
    (field("RssAnon"), field("VmSwap"))
}

fn mb(kib: Option<u64>) -> String {
    kib.map_or_else(|| "?".to_owned(), |k| format!("{} MB", k / 1024))
}

/// One line in the log with the memory now. `when` says why (start, tick).
#[cfg(target_os = "linux")]
pub fn log_memory(when: &str) {
    match std::fs::read_to_string("/proc/self/status") {
        Ok(text) => {
            let (anon, swap) = parse_status(&text);
            tracing::info!("memory ({when}): anon {} swap {}", mb(anon), mb(swap));
        }
        Err(e) => tracing::debug!("memory not read: {e}"),
    }
}

#[cfg(not(target_os = "linux"))]
pub fn log_memory(_when: &str) {}

#[cfg(test)]
mod tests {
    use super::*;

    const STATUS: &str = "Name:\tkopermail\nVmRSS:\t  300000 kB\nRssAnon:\t  123456 kB\n\
                          RssFile:\t   50000 kB\nVmSwap:\t    2048 kB\n";

    #[test]
    fn reads_anon_and_swap() {
        assert_eq!(parse_status(STATUS), (Some(123_456), Some(2048)));
    }

    #[test]
    fn a_missing_or_broken_field_is_none() {
        assert_eq!(parse_status("Name:\tx\n"), (None, None));
        assert_eq!(
            parse_status("RssAnon:\tlots kB\nVmSwap:\t0 kB\n"),
            (None, Some(0))
        );
        // a field that only starts the same is not taken
        assert_eq!(parse_status("RssAnonX:\t5 kB\n"), (None, None));
    }

    #[test]
    fn the_beat_says_yes_every_half_hour() {
        let mut b = MemBeat::default();
        let yes: Vec<u32> = (1..=90).filter(|_| b.tick()).collect();
        assert_eq!(yes.len(), 3);
    }

    #[test]
    fn megabytes_or_a_question_mark() {
        assert_eq!(mb(Some(2048)), "2 MB");
        assert_eq!(mb(None), "?");
    }
}
