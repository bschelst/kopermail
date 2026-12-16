// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The clock as unix seconds, one place in stead of a copy in every module.

/// Seconds since 1970, 0 when the clock of the machine is before that.
pub fn unix_now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(i64::MAX))
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_clock_is_after_2025() {
        assert!(super::unix_now() > 1_735_689_600);
    }
}
