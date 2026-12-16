// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Windows (wasapi) and macos (coreaudio): the default microphone in the rate and the
//! channels it has, made mono and 16 kHz here.

use std::sync::mpsc::SyncSender;

use anyhow::{Context as _, Result, anyhow, bail};
use cpal::traits::{DeviceTrait as _, HostTrait as _, StreamTrait as _};
use cpal::{FromSample, Sample as _, SampleFormat, SizedSample, StreamConfig};

use crate::resample::Resampler;

pub(super) struct Open {
    _stream: cpal::Stream,
}

fn stream<T>(device: &cpal::Device, config: StreamConfig, out: SyncSender<Result<Vec<f32>>>) -> Result<cpal::Stream>
where
    T: SizedSample,
    f32: FromSample<T>,
{
    let mut to_16k = Resampler::new(config.sample_rate, config.channels);
    let failed = out.clone();
    let s = device.build_input_stream(
        config,
        move |data: &[T], _: &cpal::InputCallbackInfo| {
            let sound = to_16k.push(data.iter().map(|s| f32::from_sample(*s)));
            let _ = out.try_send(Ok(sound));
        },
        move |e: cpal::Error| {
            // a part that came too late is no reason to stop
            if !matches!(e.kind(), cpal::ErrorKind::Xrun) {
                let _ = failed.try_send(Err(anyhow!("the microphone stopped: {e}")));
            }
        },
        None,
    )?;
    Ok(s)
}

pub(super) fn open(out: SyncSender<Result<Vec<f32>>>) -> Result<Open> {
    let device = cpal::default_host()
        .default_input_device()
        .context("no microphone found")?;
    let found = device
        .default_input_config()
        .context("the microphone can not be used, check the privacy settings of the system")?;
    let config: StreamConfig = found.config();
    let opened = match found.sample_format() {
        SampleFormat::F32 => stream::<f32>(&device, config, out),
        SampleFormat::F64 => stream::<f64>(&device, config, out),
        SampleFormat::I16 => stream::<i16>(&device, config, out),
        SampleFormat::U16 => stream::<u16>(&device, config, out),
        SampleFormat::I32 => stream::<i32>(&device, config, out),
        SampleFormat::I24 => stream::<cpal::I24>(&device, config, out),
        SampleFormat::U8 => stream::<u8>(&device, config, out),
        other => bail!("the microphone gives sound as {other}, that is not supported"),
    }
    .context("the microphone can not be opened, check the privacy settings of the system")?;
    opened.play().context("the microphone does not start")?;
    Ok(Open { _stream: opened })
}
