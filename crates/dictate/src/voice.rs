// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Is this a voice? Loud is not enough: typing, a chair or breathing is loud too, and the
//! speech model makes whole sentences of it. The small model of Silero (MIT) knows the
//! difference, it costs about a hundredth of the time of the speech.

use std::ops::Range;
use std::path::Path;

use anyhow::{Context as _, Result};
use whisper_rs::{WhisperVadContext, WhisperVadContextParams};

use crate::RATE;

/// inside the program, so there is nothing extra to download
const MODEL: &[u8] = include_bytes!("../assets/silero-v5.1.2.bin");
const FILE: &str = "silero-v5.1.2.bin";
/// it looks at parts of 32 ms
const PART: usize = 512;
/// measured: speech goes over 0.9, also very soft. Typing, breathing and fans stay under 0.25
const VOICE: f32 = 0.5;
/// a short "ja" has about 8 of them
const MIN_VOICE: usize = 3;
/// so much around the voice stays, for the first and last letter
const AROUND: usize = RATE * 2 / 5;

pub(crate) struct Voice {
    vad: WhisperVadContext,
}

impl Voice {
    /// `dir` is the folder of the speech models. whisper.cpp only takes a file.
    pub(crate) fn load(dir: &Path) -> Result<Self> {
        let file = dir.join(FILE);
        let good = || std::fs::read(&file).is_ok_and(|b| b == MODEL);
        if !good() {
            // two helpers can start together, so each writes its own and puts it in place
            let new = dir.join(format!("{FILE}.{}", std::process::id()));
            let done = std::fs::write(&new, MODEL).and_then(|()| std::fs::rename(&new, &file));
            if done.is_err() {
                let _ = std::fs::remove_file(&new);
            }
            // windows does not replace a file that the other helper reads just now, that one is fine
            if !good() {
                done.context("the voice model could not be written")?;
            }
        }
        let path = file.to_str().context("the folder has a strange name")?;
        let mut p = WhisperVadContextParams::new();
        p.set_n_threads(1);
        Ok(Self { vad: WhisperVadContext::new(path, p).context("the voice model does not load")? })
    }

    /// The part of the sound with the voice, None when nobody speaks.
    pub(crate) fn find(&mut self, sound: &[f32]) -> Result<Option<Range<usize>>> {
        // less then one part gives an empty list, whisper-rs can not handle that
        if sound.len() < PART {
            return Ok(None);
        }
        self.vad.detect_speech(sound).context("the voice model stopped")?;
        Ok(voiced(self.vad.probabilities(), sound.len()))
    }
}

fn voiced(chances: &[f32], len: usize) -> Option<Range<usize>> {
    let is = |c: &f32| *c > VOICE;
    if chances.iter().filter(|c| is(c)).count() < MIN_VOICE {
        return None;
    }
    let first = chances.iter().position(is)?;
    let last = chances.iter().rposition(is)?;
    let range = (first * PART).saturating_sub(AROUND)..((last + 1) * PART + AROUND).min(len);
    (range.start < range.end).then_some(range)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_voice_stays() {
        let mut c = vec![0.1; 200];
        assert_eq!(voiced(&c, 200 * PART), None);
        c[100] = 0.9;
        c[101] = 0.9;
        assert_eq!(voiced(&c, 200 * PART), None);
        c[110] = 0.9;
        assert_eq!(voiced(&c, 200 * PART), Some(100 * PART - AROUND..111 * PART + AROUND));
        // at the edges it stays inside the sound
        assert_eq!(voiced(&[0.9; 5], 5 * PART - 100), Some(0..5 * PART - 100));
        assert_eq!(voiced(&[], 0), None);
        assert_eq!(voiced(&[f32::NAN; 9], 9 * PART), None);
    }

    #[test]
    fn noise_is_no_voice() {
        let dir = std::env::temp_dir().join(format!("dictate-voice-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        // a half written file of before gets replaced
        std::fs::write(dir.join(FILE), b"half").unwrap();
        let mut voice = Voice::load(&dir).unwrap();
        let mut seed = 1u32;
        let clicks: Vec<f32> = (0..RATE * 3)
            .map(|i| {
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                let loud = if i % 3040 < 320 { 0.25 } else { 0.001 };
                (seed as f32 / u32::MAX as f32 - 0.5) * loud
            })
            .collect();
        assert_eq!(voice.find(&clicks).unwrap(), None);
        assert_eq!(voice.find(&vec![0.0; RATE]).unwrap(), None);
        assert_eq!(voice.find(&[]).unwrap(), None);
        assert_eq!(voice.find(&[0.1; PART + 1]).unwrap(), None);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
