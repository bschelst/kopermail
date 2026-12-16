// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! From the rate of a sound card to 16 kHz mono. Every sample out is the mean of the
//! samples in that fall in its time, that also takes the too high tones away. Good enough
//! for speech and no library.

use crate::RATE;

pub(crate) struct Resampler {
    channels: usize,
    /// samples in for one out
    ratio: f64,
    frame: Vec<f32>,
    /// the part of a sample out that is being filled
    sum: f64,
    filled: f64,
}

impl Resampler {
    pub(crate) fn new(rate: u32, channels: u16) -> Self {
        Self {
            channels: usize::from(channels.max(1)),
            ratio: f64::from(rate.max(1)) / RATE as f64,
            frame: Vec::new(),
            sum: 0.0,
            filled: 0.0,
        }
    }

    /// The samples of all channels one after the other, like a sound card gives them.
    pub(crate) fn push(&mut self, sound: impl Iterator<Item = f32>) -> Vec<f32> {
        let mut out = Vec::new();
        for s in sound {
            self.frame.push(s);
            if self.frame.len() < self.channels {
                continue;
            }
            let mono = f64::from(self.frame.iter().sum::<f32>()) / self.channels as f64;
            self.frame.clear();
            // one sample in is "1" of time, it can fill more then one out (8 kHz headset)
            let mut left = 1.0;
            while self.filled + left >= self.ratio {
                let take = self.ratio - self.filled;
                out.push(((self.sum + mono * take) / self.ratio) as f32);
                left -= take;
                self.sum = 0.0;
                self.filled = 0.0;
            }
            self.sum += mono * left;
            self.filled += left;
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_second_stays_a_second() {
        for (rate, channels) in [(48_000, 2), (44_100, 1), (16_000, 1), (8_000, 1), (96_000, 6)] {
            let mut r = Resampler::new(rate, channels);
            let n = rate as usize * usize::from(channels);
            let mut out = Vec::new();
            for _ in 0..10 {
                out.extend(r.push(std::iter::repeat_n(0.5, n / 10)));
            }
            assert!(out.len().abs_diff(RATE) <= 1, "{rate} gave {}", out.len());
            assert!(out.iter().all(|s| (s - 0.5).abs() < 1e-3));
        }
    }

    #[test]
    fn the_channels_are_mixed() {
        let mut r = Resampler::new(16_000, 2);
        assert_eq!(r.push([1.0, 0.0, 0.0, 0.5].into_iter()), vec![0.5, 0.25]);
    }
}
