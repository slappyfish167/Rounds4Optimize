//! cpal output stream. The callback owns the [`Mixer`]; the game talks to it
//! through a bounded channel (`try_send` / `try_recv` on a preallocated array
//! channel: neither side blocks and nothing allocates per callback).

use std::sync::Arc;
use std::sync::mpsc::{Receiver, SyncSender, sync_channel};

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, SizedSample};

use crate::mixer::{Command, Mixer, SharedStats};
use crate::synth::Bank;

/// Commands buffered between two audio callbacks.
pub const QUEUE: usize = 512;
/// Mixer scratch per callback chunk (frames x channels). Larger device buffers are mixed in chunks.
const SCRATCH: usize = 8192;

pub struct DeviceOut {
    // Dropping the stream stops the callback.
    _stream: cpal::Stream,
    pub name: String,
    pub rate: u32,
    pub channels: u16,
}

pub fn open(bank: Arc<Bank>, stats: Arc<SharedStats>) -> Result<(DeviceOut, SyncSender<Command>), String> {
    let host = cpal::default_host();
    let device = host.default_output_device().ok_or("no audio output device")?;
    let name = device.description().map(|d| d.name().to_string()).unwrap_or_else(|_| "audio device".into());
    let supported = device.default_output_config().map_err(|e| format!("audio config: {e}"))?;
    let format = supported.sample_format();
    let config: cpal::StreamConfig = supported.into();
    let (rate, channels) = (config.sample_rate, config.channels);
    let (tx, rx) = sync_channel::<Command>(QUEUE);
    let mixer = Mixer::new(bank, rate, stats);
    let stream = match format {
        cpal::SampleFormat::F32 => build::<f32>(&device, config, mixer, rx),
        cpal::SampleFormat::I16 => build::<i16>(&device, config, mixer, rx),
        cpal::SampleFormat::U16 => build::<u16>(&device, config, mixer, rx),
        cpal::SampleFormat::I32 => build::<i32>(&device, config, mixer, rx),
        other => return Err(format!("unsupported sample format {other}")),
    }?;
    stream.play().map_err(|e| format!("audio start: {e}"))?;
    Ok((DeviceOut { _stream: stream, name, rate, channels }, tx))
}

fn build<T>(device: &cpal::Device, config: cpal::StreamConfig, mut mixer: Mixer, rx: Receiver<Command>) -> Result<cpal::Stream, String>
where
    T: SizedSample + FromSample<f32>,
{
    let ch = config.channels.max(1) as usize;
    let mut scratch = vec![0.0f32; SCRATCH - SCRATCH % ch];
    device
        .build_output_stream(
            config,
            move |data: &mut [T], _| {
                ss_core::zone!("audio callback");
                // Bounded: at most one queue's worth of commands per callback.
                for _ in 0..QUEUE {
                    match rx.try_recv() {
                        Ok(c) => mixer.handle(c),
                        Err(_) => break,
                    }
                }
                for chunk in data.chunks_mut(scratch.len()) {
                    let buf = &mut scratch[..chunk.len()];
                    mixer.render(buf, ch);
                    for (o, s) in chunk.iter_mut().zip(buf.iter()) {
                        *o = T::from_sample(*s);
                    }
                }
            },
            |e| eprintln!("audio stream error: {e}"),
            None,
        )
        .map_err(|e| format!("audio stream: {e}"))
}
