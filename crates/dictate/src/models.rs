// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The speech models to download: files of the whisper.cpp project (MIT).

use std::io::Read as _;
use std::path::{Path, PathBuf};

use sha2::{Digest as _, Sha256};

#[derive(Debug, PartialEq, Eq)]
pub struct Model {
    /// for the settings file
    pub id: &'static str,
    pub name: &'static str,
    pub about: &'static str,
    pub file: &'static str,
    pub bytes: u64,
    pub sha256: &'static str,
}

/// the version is in the address, so the file can never change under the checksum
const BASE: &str = "https://huggingface.co/ggerganov/whisper.cpp/resolve/5359861c739e955e79d9a303bcbc70fb988958b1/";

pub const MODELS: &[Model] = &[
    Model {
        id: "small",
        name: lang::tk!("Standard"),
        about: lang::tk!("Good for most languages"),
        file: "ggml-small-q5_1.bin",
        bytes: 190_085_487,
        sha256: "ae85e4a935d7a567bd102fe55afc16bb595bdb618e11b2fc7591bc08120411bb",
    },
    Model {
        id: "base",
        name: lang::tk!("speech model|Light"),
        about: lang::tk!("Faster on an older computer, with more mistakes"),
        file: "ggml-base-q5_1.bin",
        bytes: 59_707_625,
        sha256: "422f1ae452ade6f30a004d7e5c6a43195e4433bc370bf23fac9cc591f01a8898",
    },
    Model {
        id: "large",
        name: lang::tk!("Best"),
        about: lang::tk!("The fewest mistakes, only for a fast computer"),
        file: "ggml-large-v3-turbo-q5_0.bin",
        bytes: 574_041_195,
        sha256: "394221709cd5ad1f40c46e6031ca61bce88931e6e088c188294c6d5a55ffa7e2",
    },
];

/// The model of the settings, the first one when that is not known.
pub fn by_id(id: &str) -> &'static Model {
    MODELS.iter().find(|m| m.id == id).unwrap_or(&MODELS[0])
}

impl Model {
    pub fn url(&self) -> String {
        format!("{BASE}{}", self.file)
    }

    pub fn path(&self, dir: &Path) -> PathBuf {
        dir.join(self.file)
    }

    /// There and complete. The checksum was looked at when it came in.
    pub fn installed(&self, dir: &Path) -> bool {
        std::fs::metadata(self.path(dir)).is_ok_and(|m| m.is_file() && m.len() == self.bytes)
    }

    /// Is this file really the model: the size and the checksum.
    pub fn check(&self, file: &Path) -> Result<(), String> {
        let mut from = std::fs::File::open(file).map_err(|e| e.to_string())?;
        let mut sum = Sha256::new();
        let mut part = vec![0u8; 1 << 20];
        let mut total = 0;
        loop {
            let n = from.read(&mut part).map_err(|e| e.to_string())?;
            if n == 0 {
                break;
            }
            total += n as u64;
            sum.update(&part[..n]);
        }
        let got: String = sum.finalize().iter().map(|b| format!("{b:02x}")).collect();
        if total != self.bytes || got != self.sha256 {
            return Err("the file is not complete or not the right one".into());
        }
        Ok(())
    }

    pub fn remove(&self, dir: &Path) -> std::io::Result<()> {
        std::fs::remove_file(self.path(dir))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_list_is_sound() {
        for m in MODELS {
            assert_eq!(m.sha256.len(), 64);
            assert!(m.url().starts_with("https://") && m.url().ends_with(m.file));
            assert_eq!(by_id(m.id), m);
        }
        assert_eq!(by_id("gone").id, "small");
    }

    #[test]
    fn a_wrong_file_is_refused() {
        let f = std::env::temp_dir().join(format!("dictate-check-{}", std::process::id()));
        std::fs::write(&f, b"no model").unwrap();
        assert!(MODELS[0].check(&f).is_err());
        std::fs::remove_file(&f).unwrap();
        assert!(MODELS[0].check(&f).is_err());
    }
}
