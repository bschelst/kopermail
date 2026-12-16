// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Cuts the sound of the microphone in sentences: a piece starts when somebody speaks and
//! ends at a pause. This only listens how loud it is, `voice` looks if it is a voice.

use std::collections::VecDeque;

use crate::RATE;

/// one step of 30 ms
pub(crate) const STEP: usize = RATE * 30 / 1000;
/// this much from before the first loud step goes along, else the first letter is gone
const LEAD_STEPS: usize = 10;
/// a pause this long ends the sentence
const PAUSE_STEPS: usize = 23;
/// shorter speech is a click or a cough
const MIN_LOUD_STEPS: usize = 6;
/// never longer then this at once (14 s), the text would take too long to come
const MAX_STEPS: usize = 14_000 / 30;
/// quieter is never speech, also in a room without any noise
/// Low, the microphone of many laptops is soft
const MIN_LOUD: f32 = 0.002;
/// speech is this many times louder then the noise of the room
const OVER_NOISE: f32 = 3.0;
/// a loud room may not make speech impossible
const MAX_NOISE: f32 = 0.03;

pub(crate) struct Cutter {
    rest: Vec<f32>,
    lead: VecDeque<f32>,
    piece: Vec<f32>,
    loud: usize,
    quiet: usize,
    noise: f32,
    level: f32,
}

impl Default for Cutter {
    fn default() -> Self {
        Self {
            rest: Vec::new(),
            lead: VecDeque::new(),
            piece: Vec::new(),
            loud: 0,
            quiet: 0,
            noise: MIN_LOUD / OVER_NOISE,
            level: 0.0,
        }
    }
}

impl Cutter {
    /// More sound in, the sentences that are complete out.
    pub(crate) fn push(&mut self, sound: &[f32]) -> Vec<Vec<f32>> {
        self.rest.extend_from_slice(sound);
        let rest = std::mem::take(&mut self.rest);
        let steps = rest.chunks_exact(STEP);
        self.rest = steps.remainder().to_vec();
        steps.filter_map(|s| self.step(s)).collect()
    }

    fn step(&mut self, step: &[f32]) -> Option<Vec<f32>> {
        let rms = (step.iter().map(|s| s * s).sum::<f32>() / step.len() as f32).sqrt();
        // a broken driver can give NaN, that would stick in the noise for ever
        let rms = if rms.is_finite() { rms } else { 0.0 };
        self.level = rms;
        let loud = rms > (self.noise * OVER_NOISE).max(MIN_LOUD);
        // quick down, slow up: speech itself hardly moves the noise
        let speed = if rms < self.noise { 0.2 } else { 0.004 };
        self.noise = (self.noise + (rms - self.noise) * speed).min(MAX_NOISE);
        if self.piece.is_empty() && !loud {
            self.lead.extend(step);
            while self.lead.len() > LEAD_STEPS * STEP {
                self.lead.pop_front();
            }
            return None;
        }
        if self.piece.is_empty() {
            self.piece.extend(self.lead.drain(..));
        }
        self.piece.extend_from_slice(step);
        if loud {
            self.loud += 1;
            self.quiet = 0;
        } else {
            self.quiet += 1;
        }
        let full = self.piece.len() >= MAX_STEPS * STEP;
        if self.quiet >= PAUSE_STEPS || full { self.finish() } else { None }
    }

    /// What is there now, also without a pause after it.
    pub(crate) fn finish(&mut self) -> Option<Vec<f32>> {
        let (piece, loud) = (std::mem::take(&mut self.piece), self.loud);
        self.loud = 0;
        self.quiet = 0;
        (loud >= MIN_LOUD_STEPS).then_some(piece)
    }

    /// 0 to 1 for the glow around the microphone. Normal speech is around the middle.
    pub(crate) fn level(&self) -> f32 {
        (self.level * 8.0).powf(0.4).clamp(0.0, 1.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(ms: usize, loud: f32) -> Vec<f32> {
        (0..RATE * ms / 1000).map(|i| (i as f32 * 0.2).sin() * loud).collect()
    }

    #[test]
    fn silence_gives_nothing() {
        let mut c = Cutter::default();
        assert!(c.push(&tone(5000, 0.0)).is_empty());
        assert!(c.push(&tone(5000, 0.001)).is_empty());
        assert!(c.finish().is_none());
    }

    #[test]
    fn a_pause_cuts_two_sentences() {
        let mut c = Cutter::default();
        let sound = [tone(500, 0.0), tone(1500, 0.2), tone(1000, 0.0), tone(1200, 0.2), tone(1000, 0.0)].concat();
        // in odd parts, like a sound card gives them
        let got: Vec<_> = sound.chunks(441).flat_map(|p| c.push(p)).collect();
        assert_eq!(got.len(), 2);
        // the lead and the pause are in it
        assert!(got[0].len() > RATE * 3 / 2 && got[0].len() < RATE * 3);
    }

    #[test]
    fn a_soft_microphone_is_heard() {
        let mut c = Cutter::default();
        assert_eq!(c.push(&[tone(500, 0.0), tone(1500, 0.006), tone(1000, 0.0)].concat()).len(), 1);
    }

    #[test]
    fn a_click_is_no_sentence() {
        let mut c = Cutter::default();
        assert!(c.push(&[tone(500, 0.0), tone(60, 0.5), tone(1500, 0.0)].concat()).is_empty());
    }

    #[test]
    fn endless_talk_is_cut_and_stop_gives_the_rest() {
        let mut c = Cutter::default();
        let got = c.push(&tone(20_000, 0.3));
        assert_eq!(got.len(), 1);
        assert!(got[0].len() <= MAX_STEPS * STEP);
        assert!(c.finish().is_some());
    }

    #[test]
    fn broken_samples_do_not_stop_it() {
        let mut c = Cutter::default();
        c.push(&[f32::NAN; STEP * 3]);
        assert_eq!(c.push(&[tone(1000, 0.2), tone(1000, 0.0)].concat()).len(), 1);
    }
}
