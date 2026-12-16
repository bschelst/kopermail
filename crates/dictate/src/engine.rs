// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The speech model: whisper.cpp on the processor.

use std::path::Path;

use anyhow::{Context as _, Result, bail};
use whisper_rs::{
    FullParams, SamplingStrategy, WhisperContext, WhisperContextParameters, WhisperSegment,
    WhisperState,
};

use crate::RATE;
use crate::voice::Voice;

/// the model looks at 50 parts a second, 1500 of them is its 30 s window. Only the part
/// with speech is looked at, that is 4 times faster on a laptop
const PARTS_PER_SECOND: usize = 50;
const SPARE_PARTS: usize = 64;
const MIN_PARTS: usize = 256;
const MAX_PARTS: usize = 1500;
/// more threads make it slower, they wait for the memory
const MAX_THREADS: usize = 8;
/// how sure the model is of its words (the mean of the logs). Measured: speech stays over
/// -1.1, what it makes of noise is mostly under -1.5. Its own "no speech" is always 0 here
const MIN_SURE: f32 = -1.5;

pub(crate) struct Engine {
    state: WhisperState,
    /// None when it could not start, then only the loudness decides
    voice: Option<Voice>,
    threads: i32,
}

/// The release is built for processors with avx2 (2013 and later). On a older one the
/// first sum would end the helper without a word.
fn check_processor() -> Result<()> {
    #[cfg(target_arch = "x86_64")]
    if !(is_x86_feature_detected!("avx2") && is_x86_feature_detected!("fma") && is_x86_feature_detected!("f16c")) {
        bail!("the processor of this computer is too old for dictating (it has no AVX2)");
    }
    Ok(())
}

impl Engine {
    pub(crate) fn load(model: &Path) -> Result<Self> {
        check_processor()?;
        // its own lines go to our log (nowhere in the helper) and not in the json
        whisper_rs::install_logging_hooks();
        if !model.is_file() {
            bail!("the speech model is not there, download it in Settings");
        }
        let context = WhisperContext::new_with_params(model, WhisperContextParameters::default())
            .context("the speech model does not load, remove it in Settings and download it again")?;
        let state = context.create_state().context("not enough memory for the speech model")?;
        // half of them: the other half are mostly the same cores again
        let cores = std::thread::available_parallelism().map_or(4, usize::from);
        let voice = model.parent().and_then(|dir| Voice::load(dir).ok());
        Ok(Self { state, voice, threads: (cores / 2).clamp(1, MAX_THREADS) as i32 })
    }

    /// The words in it, empty when nobody speaks.
    pub(crate) fn text(&mut self, sound: &[f32], language: &str) -> Result<String> {
        let sound = match self.voice.as_mut().map(|v| v.find(sound)) {
            Some(Ok(None)) => return Ok(String::new()),
            Some(Ok(Some(part))) => &sound[part],
            Some(Err(_)) | None => sound,
        };
        let mut p = FullParams::new(SamplingStrategy::Greedy { best_of: 1 });
        p.set_n_threads(self.threads);
        p.set_language(Some(language));
        p.set_translate(false);
        p.set_print_progress(false);
        p.set_print_realtime(false);
        p.set_print_timestamps(false);
        p.set_print_special(false);
        p.set_no_timestamps(true);
        p.set_single_segment(true);
        p.set_no_context(true);
        p.set_suppress_nst(true);
        // no second and third try on a hard sentence, each costs the whole time again
        p.set_temperature_inc(0.0);
        let parts = sound.len() * PARTS_PER_SECOND / RATE + SPARE_PARTS;
        p.set_audio_ctx(parts.clamp(MIN_PARTS, MAX_PARTS) as i32);
        self.state.full(p, sound).context("the speech could not be read")?;
        let text = (0..self.state.full_n_segments())
            .filter_map(|i| self.state.get_segment(i))
            .filter(|s| sure(s) >= MIN_SURE)
            .filter_map(|s| s.to_str_lossy().ok().map(|t| t.into_owned()))
            .collect::<String>();
        Ok(crate::worker::tidy(&text))
    }
}

fn sure(segment: &WhisperSegment) -> f32 {
    let words: Vec<f32> = (0..segment.n_tokens())
        .filter_map(|i| segment.get_token(i))
        .map(|t| t.token_probability().max(1e-6).ln())
        .collect();
    words.iter().sum::<f32>() / words.len().max(1) as f32
}
