// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Settings > Privacy & security: tracker protection (off until the user turns it on)
//! and the phishing warnings (the two quiet ones on, the external bar off).

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Privacy {
    /// spy pixels out of every mail before it is drawn, with a count above the mail
    pub block_trackers: bool,
    /// utm_ and the click ids of ad networks out of a link that is opened
    pub clean_links: bool,
    /// ask first when a link text says an other site than where the link goes
    pub warn_links: bool,
    /// a warning above mail from a domain that only looks like the own one or a brand
    pub warn_lookalike: bool,
    /// a bar above mail from outside the own organisation (work accounts)
    pub external_banner: bool,
}

impl Default for Privacy {
    fn default() -> Self {
        Self {
            block_trackers: false,
            clean_links: false,
            // a warning only shows when something is wrong, so on from the start
            warn_links: true,
            warn_lookalike: true,
            // on every outside mail: too much for everybody, the user turns it on
            external_banner: false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_also_from_an_old_file() {
        let d = Privacy::default();
        assert!(!d.block_trackers && !d.clean_links && !d.external_banner);
        assert!(d.warn_links && d.warn_lookalike);
        let old: Privacy = serde_json::from_str(r#"{"block_trackers":true}"#).unwrap();
        assert_eq!(old, Privacy { block_trackers: true, ..Privacy::default() });
    }
}
