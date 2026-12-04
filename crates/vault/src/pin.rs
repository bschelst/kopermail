// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The pin of the screen lock: kept as an argon2 hash with its own salt, never as text.
//! It guards the open screen, not the files: those are guarded by the cache key in the
//! system keyring.

use argon2::Argon2;
use argon2::password_hash::{
    PasswordHash, PasswordHasher, PasswordVerifier, SaltString, rand_core::OsRng,
};

/// a new pin is at least this many digits
pub const MIN_PIN: usize = 6;
/// and at most this many
pub const MAX_PIN: usize = 10;
/// a pin set before the 6 to 10 rule (4 to 12 digits) still unlocks
const OLD_MIN_PIN: usize = 4;
const OLD_MAX_PIN: usize = 12;
/// a stored hash longer than this is no hash of ours
const MAX_HASH: usize = 512;

/// A new pin: only digits, MIN_PIN to MAX_PIN of them.
pub fn valid_pin(pin: &str) -> bool {
    (MIN_PIN..=MAX_PIN).contains(&pin.len()) && pin.chars().all(|c| c.is_ascii_digit())
}

/// What may be checked against a stored hash: also an older, shorter or longer pin.
fn checkable_pin(pin: &str) -> bool {
    (OLD_MIN_PIN..=OLD_MAX_PIN).contains(&pin.len()) && pin.chars().all(|c| c.is_ascii_digit())
}

/// The hash to keep in the settings (phc string: algorithm, salt and hash in one).
pub fn hash_pin(pin: &str) -> Result<String, String> {
    if !valid_pin(pin) {
        return Err(format!("a pin is {MIN_PIN} to {MAX_PIN} digits"));
    }
    let salt = SaltString::generate(&mut OsRng);
    Argon2::default()
        .hash_password(pin.as_bytes(), &salt)
        .map(|h| h.to_string())
        .map_err(|e| format!("the pin could not be kept: {e}"))
}

/// Is this the pin of the hash? A broken hash is never a match.
pub fn check_pin(pin: &str, hash: &str) -> bool {
    if hash.len() > MAX_HASH || !checkable_pin(pin) {
        return false;
    }
    let Ok(parsed) = PasswordHash::new(hash) else {
        return false;
    };
    Argon2::default()
        .verify_password(pin.as_bytes(), &parsed)
        .is_ok()
}

/// a pattern touches at least this many of the 9 dots
pub const MIN_PATTERN: usize = 4;

/// A pattern on the 3 by 3 grid: dots 1 to 9 in the order they were touched, each once.
pub fn valid_pattern(dots: &[u8]) -> bool {
    let mut seen = [false; 10];
    (MIN_PATTERN..=9).contains(&dots.len())
        && dots.iter().all(|&d| {
            let fresh = (1..=9).contains(&d) && !seen[d as usize];
            if fresh {
                seen[d as usize] = true;
            }
            fresh
        })
}

/// The pattern as the text that gets hashed ("p:1593"), apart from any pin.
fn pattern_text(dots: &[u8]) -> String {
    let digits: String = dots.iter().map(|d| char::from(b'0' + d)).collect();
    format!("p:{digits}")
}

/// The hash of a pattern to keep in the settings, like the pin's.
pub fn hash_pattern(dots: &[u8]) -> Result<String, String> {
    if !valid_pattern(dots) {
        return Err(format!(
            "a pattern links at least {MIN_PATTERN} dots, each once"
        ));
    }
    let salt = SaltString::generate(&mut OsRng);
    Argon2::default()
        .hash_password(pattern_text(dots).as_bytes(), &salt)
        .map(|h| h.to_string())
        .map_err(|e| format!("the pattern could not be kept: {e}"))
}

/// Is this the pattern of the hash? A broken hash is never a match.
pub fn check_pattern(dots: &[u8], hash: &str) -> bool {
    if hash.len() > MAX_HASH || !valid_pattern(dots) {
        return false;
    }
    let Ok(parsed) = PasswordHash::new(hash) else {
        return false;
    };
    Argon2::default()
        .verify_password(pattern_text(dots).as_bytes(), &parsed)
        .is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pin_checks_against_its_own_hash_only() {
        let h = hash_pin("482170").unwrap();
        assert!(!h.contains("482170"), "no pin in the hash");
        assert!(check_pin("482170", &h));
        assert!(!check_pin("482171", &h));
        // the salt differs, so the same pin gives another hash
        assert_ne!(h, hash_pin("482170").unwrap());
        assert!(!check_pin("482170", "not a hash"));
        assert!(!check_pin("482170", &"x".repeat(600)));
    }

    #[test]
    fn only_digits_of_the_right_length() {
        assert!(valid_pin("123456") && valid_pin("1234567890"));
        assert!(!valid_pin("12345") && !valid_pin("12345678901"));
        assert!(!valid_pin("12a456") && !valid_pin("123 456") && !valid_pin(""));
        assert!(hash_pin("1234").is_err(), "a new pin needs 6 digits");
    }

    #[test]
    fn an_older_4_digit_pin_still_unlocks() {
        // a hash made before the 6 to 10 rule (the same argon2 call, a 4 digit pin)
        use argon2::password_hash::{PasswordHasher, SaltString, rand_core::OsRng};
        let salt = SaltString::generate(&mut OsRng);
        let old = argon2::Argon2::default()
            .hash_password(b"4821", &salt)
            .unwrap()
            .to_string();
        assert!(check_pin("4821", &old));
        assert!(!check_pin("4822", &old));
    }

    #[test]
    fn a_pattern_checks_against_its_own_hash_only() {
        assert!(valid_pattern(&[1, 5, 9, 6]));
        assert!(!valid_pattern(&[1, 5, 9]), "too short");
        assert!(!valid_pattern(&[1, 5, 1, 9]), "a dot twice");
        assert!(!valid_pattern(&[0, 5, 9, 6]) && !valid_pattern(&[1, 5, 9, 10]));
        let h = hash_pattern(&[1, 5, 9, 6]).unwrap();
        assert!(check_pattern(&[1, 5, 9, 6], &h));
        assert!(!check_pattern(&[6, 9, 5, 1], &h), "the order counts");
        // a pattern is no pin: the same digits as a pin do not match
        let pin_hash = hash_pin("159600").unwrap();
        assert!(!check_pattern(&[1, 5, 9, 6], &pin_hash));
    }
}
