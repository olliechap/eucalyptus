//! The output device and its real-time thread, through cpal.
//!
//! The device callback owns the [`AudioRenderer`] and only calls `process`, which neither
//! allocates nor locks. 16-bit devices convert through a scratch buffer made before the
//! stream starts.

use std::sync::atomic::Ordering;
use std::sync::Arc;

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{BufferSize, SampleFormat, StreamConfig, SupportedBufferSize};

use crate::engine::{AudioEngine, Backend, OutputInfo};
use crate::rt::RtShared;
use crate::spatial::OutputProfile;
use crate::{AudioConfig, AudioError};

/// Frames converted per pass for 16-bit devices.
const SCRATCH_FRAMES: usize = 1024;

/// Keeps the device stream alive. Dropping it stops the audio thread.
pub(crate) struct DeviceStream {
    _stream: cpal::Stream,
}

fn device_error(err: impl std::fmt::Display) -> AudioError {
    AudioError::Device(err.to_string())
}

fn device_name(device: &cpal::Device) -> String {
    device
        .description()
        .map(|d| d.name().to_string())
        .unwrap_or_default()
}

/// Names of the output devices the system lists.
pub fn list_output_devices() -> Result<Vec<String>, AudioError> {
    let host = cpal::default_host();
    let devices = host.output_devices().map_err(device_error)?;
    Ok(devices.map(|d| device_name(&d)).collect())
}

fn find_device(host: &cpal::Host, name: &str) -> Option<cpal::Device> {
    if !name.is_empty()
        && let Ok(mut devices) = host.output_devices()
    {
        let found = devices
            .find(|d| device_name(d) == name || d.id().map(|id| id.id() == name).unwrap_or(false));
        if found.is_some() {
            return found;
        }
    }
    host.default_output_device()
}

struct Chosen {
    config: StreamConfig,
    format: SampleFormat,
    profile: OutputProfile,
}

fn choose(device: &cpal::Device, want: &AudioConfig) -> Result<Chosen, AudioError> {
    let supported: Vec<_> = device
        .supported_output_configs()
        .map_err(device_error)?
        .filter(|c| matches!(c.sample_format(), SampleFormat::F32 | SampleFormat::I16))
        .collect();
    let profiles = [want.output, OutputProfile::Stereo];
    for profile in profiles {
        let channels = profile.channels() as u16;
        let mut matching: Vec<_> = supported
            .iter()
            .filter(|c| c.channels() == channels)
            .collect();
        // Float first.
        matching.sort_by_key(|c| c.sample_format() != SampleFormat::F32);
        let Some(range) = matching.first() else {
            continue;
        };
        let rate = want
            .sample_rate
            .clamp(range.min_sample_rate(), range.max_sample_rate());
        let buffer_size = match range.buffer_size() {
            SupportedBufferSize::Range { min, max }
                if (*min..=*max).contains(&want.buffer_frames) =>
            {
                BufferSize::Fixed(want.buffer_frames)
            }
            _ => BufferSize::Default,
        };
        return Ok(Chosen {
            config: StreamConfig {
                channels,
                sample_rate: rate,
                buffer_size,
            },
            format: range.sample_format(),
            profile,
        });
    }
    Err(AudioError::Device(
        "the device has no stereo or matching float or 16-bit output".into(),
    ))
}

/// Builds the device's stream, which renders through `render` (an
/// [`AudioRenderer`](crate::AudioRenderer)'s `process`, or a held renderer's handoff).
fn build_stream(
    device: &cpal::Device,
    chosen: &Chosen,
    mut render: impl FnMut(&mut [f32]) + Send + 'static,
    shared: Arc<RtShared>,
) -> Result<cpal::Stream, AudioError> {
    // PLAT-20: cpal makes the audio thread, so it guards itself once, on its first callback,
    // and an overflow there is reported too. Later callbacks only test the flag.
    let mut guarded = false;
    let mut render = move |buf: &mut [f32]| {
        if !guarded {
            guarded = true;
            let _ = euc_platform::guard_current_thread();
        }
        render(buf)
    };
    let errors = move |_err: cpal::Error| {
        shared.device_errors.fetch_add(1, Ordering::Relaxed);
    };
    let stream = match chosen.format {
        SampleFormat::F32 => device.build_output_stream(
            chosen.config,
            move |data: &mut [f32], _: &cpal::OutputCallbackInfo| render(data),
            errors,
            None,
        ),
        SampleFormat::I16 => {
            let channels = usize::from(chosen.config.channels);
            let mut scratch = vec![0.0f32; SCRATCH_FRAMES * channels];
            device.build_output_stream(
                chosen.config,
                move |data: &mut [i16], _: &cpal::OutputCallbackInfo| {
                    for chunk in data.chunks_mut(scratch.len()) {
                        let buf = &mut scratch[..chunk.len()];
                        render(buf);
                        for (dst, src) in chunk.iter_mut().zip(buf.iter()) {
                            *dst = (src.clamp(-1.0, 1.0) * 32767.0) as i16;
                        }
                    }
                },
                errors,
                None,
            )
        }
        _ => return Err(AudioError::Device("unsupported sample format".into())),
    };
    stream.map_err(device_error)
}

impl DeviceStream {
    /// Resumes a browser's audio context that is not running, as a gesture lets the page do;
    /// nothing elsewhere.
    pub(crate) fn resume(&self) -> Result<(), AudioError> {
        #[cfg(target_arch = "wasm32")]
        #[allow(irrefutable_let_patterns)]
        if let cpal::platform::StreamInner::WebAudio(stream) = self._stream.as_inner()
            && stream.audio_context().state() != web_sys::AudioContextState::Running
        {
            self._stream.play().map_err(device_error)?;
        }
        Ok(())
    }
}

impl AudioEngine {
    /// Opens the output device named by `config.output_device` (empty, or a name not found,
    /// is the system default) and starts the audio thread. Falls back to stereo and to the
    /// device's sample rate when the asked ones are not supported.
    ///
    /// In a browser (wasm32) the output waits for the player's first gesture
    /// ([`AudioEngine::output_waiting`], [`AudioEngine::user_gesture`]): a page may start
    /// sound only after one, and making the audio context before it logs a warning.
    pub fn open_device(config: AudioConfig) -> Result<Self, AudioError> {
        let host = cpal::default_host();
        let device = find_device(&host, &config.output_device).ok_or(AudioError::NoDevice)?;
        let chosen = choose(&device, &config)?;
        let mut config = config;
        config.output = chosen.profile;
        let (mut engine, mut renderer) = AudioEngine::build(
            config,
            chosen.config.sample_rate,
            usize::from(chosen.config.channels),
        )?;
        engine.output = Some(OutputInfo {
            device: device_name(&device),
            sample_rate: chosen.config.sample_rate,
            channels: chosen.config.channels,
            buffer_frames: match chosen.config.buffer_size {
                BufferSize::Fixed(frames) => Some(frames),
                BufferSize::Default => None,
            },
        });
        let shared = Arc::clone(engine.shared());
        if cfg!(target_arch = "wasm32") {
            engine.hold_output(
                renderer,
                Box::new(move |mut handoff| {
                    let render = move |out: &mut [f32]| handoff.process(out);
                    let stream = build_stream(&device, &chosen, render, Arc::clone(&shared))?;
                    stream.play().map_err(device_error)?;
                    Ok(Backend::Device(DeviceStream { _stream: stream }))
                }),
            );
        } else {
            let render = move |out: &mut [f32]| renderer.process(out);
            let stream = build_stream(&device, &chosen, render, shared)?;
            stream.play().map_err(device_error)?;
            engine.backend = Backend::Device(DeviceStream { _stream: stream });
        }
        Ok(engine)
    }
}
