// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Names of the keyring entries and files of a account on a own mail server (imap,
//! pop3). The window app and the terminal both need them, so they live here: a other
//! name in one of the two would mean a password that is not found.

/// keyring name of the google client secret (one for all accounts)
pub const GOOGLE_CLIENT_SECRET: &str = "google-client-secret";

/// the local mailbox of a pop account, next to its cache
pub const POP_MAILBOX: &str = "pop.db";

/// Keyring name of the password of an imap or pop account.
pub fn imap_secret_name(id: &str) -> String {
    format!("imap-password:{id}")
}

/// Keyring name of the google refresh token of an account.
pub fn google_secret_name(id: &str) -> String {
    format!("google-refresh:{id}")
}

#[cfg(test)]
mod tests {
    use super::*;

    // same names as the window app has always used, a change loses every stored secret
    #[test]
    fn names_stay_the_same() {
        assert_eq!(imap_secret_name("a1"), "imap-password:a1");
        assert_eq!(google_secret_name("a1"), "google-refresh:a1");
        assert_eq!(GOOGLE_CLIENT_SECRET, "google-client-secret");
        assert_eq!(POP_MAILBOX, "pop.db");
    }
}
