//! The output device and its real-time thread, through cpal.
//!
//! The device callback owns the [`AudioRenderer`] and only calls `process`, which neither
//! allocates nor locks. 16-bit devices convert through a scratch buffer made before the
//! stream starts.

use std::sync::atomic::Ordering;
use std::sync::Arc;

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{
    BufferSize, ErrorKind, SampleFormat, StreamConfig, SupportedBufferSize,
    SupportedStreamConfigRange,
};

use crate::engine::{AudioEngine, OutputInfo};
use crate::mic::{MicStream, MIC_RATE};
use crate::output::{OutputFeed, OutputHost, OutputLost, OutputStream};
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

/// Names of the microphones and other inputs the system lists.
pub fn list_input_devices() -> Result<Vec<String>, AudioError> {
    let host = cpal::default_host();
    let devices = host.input_devices().map_err(device_error)?;
    Ok(devices.map(|d| device_name(&d)).collect())
}

/// How much sound an input gives a callback, where the device takes a request: 10 ms at 48 kHz.
const INPUT_FRAMES: u32 = 480;

impl MicStream {
    /// Opens the microphone called `name`; empty, or a name not found, is the system's
    /// default. Fails with [`AudioError::NoDevice`] on a computer without one, and with the
    /// system's words where the player has not let the game record. Not in a browser.
    pub fn open(name: &str) -> Result<Self, AudioError> {
        if cfg!(target_arch = "wasm32") {
            return Err(AudioError::Device(
                "no microphone in a browser build".into(),
            ));
        }
        let host = cpal::default_host();
        let named = (!name.is_empty())
            .then(|| host.input_devices().ok()?.find(|d| device_name(d) == name))
            .flatten();
        let device = named
            .or_else(|| host.default_input_device())
            .ok_or(AudioError::NoDevice)?;
        let supported: Vec<_> = device
            .supported_input_configs()
            .map_err(device_error)?
            .collect();
        let chosen = pick_input(&supported)?;
        let channels = usize::from(chosen.config.channels);
        let (mic, mut feed) = MicStream::fed(chosen.config.sample_rate, channels)?;
        let lost = feed.lost();
        let errors = move |err: cpal::Error| {
            if ends_the_stream(err.kind()) {
                lost.set();
            }
        };
        let mut guarded = false;
        let mut record = move |samples: &[f32]| {
            if !guarded {
                guarded = true;
                let _ = euc_platform::guard_current_thread();
            }
            feed.push(samples);
        };
        let stream = match chosen.format {
            SampleFormat::F32 => device.build_input_stream(
                chosen.config,
                move |data: &[f32], _: &cpal::InputCallbackInfo| record(data),
                errors,
                None,
            ),
            _ => {
                let mut scratch = vec![0.0_f32; SCRATCH_FRAMES * channels];
                device.build_input_stream(
                    chosen.config,
                    move |data: &[i16], _: &cpal::InputCallbackInfo| {
                        for chunk in data.chunks(scratch.len()) {
                            let buf = &mut scratch[..chunk.len()];
                            for (to, from) in buf.iter_mut().zip(chunk) {
                                *to = f32::from(*from) / 32_768.0;
                            }
                            record(buf);
                        }
                    },
                    errors,
                    None,
                )
            }
        };
        let stream = stream.map_err(device_error)?;
        stream.play().map_err(device_error)?;
        Ok(mic.on_device(device_name(&device), Box::new(stream)))
    }
}

/// How a microphone is opened: 48 kHz when it can, else the nearest rate; the fewest channels;
/// float before 16-bit.
fn pick_input(supported: &[SupportedStreamConfigRange]) -> Result<Chosen, AudioError> {
    let off = |c: &SupportedStreamConfigRange| {
        let rate = MIC_RATE.clamp(c.min_sample_rate(), c.max_sample_rate());
        rate.abs_diff(MIC_RATE)
    };
    let range = supported
        .iter()
        .filter(|c| c.channels() > 0)
        .filter(|c| matches!(c.sample_format(), SampleFormat::F32 | SampleFormat::I16))
        .min_by_key(|c| (off(c), c.channels(), c.sample_format() != SampleFormat::F32))
        .ok_or_else(|| AudioError::Device("the input has no float or 16-bit samples".into()))?;
    let buffer_size = match range.buffer_size() {
        SupportedBufferSize::Range { min, max } if (*min..=*max).contains(&INPUT_FRAMES) => {
            BufferSize::Fixed(INPUT_FRAMES)
        }
        _ => BufferSize::Default,
    };
    Ok(Chosen {
        config: StreamConfig {
            channels: range.channels(),
            sample_rate: MIC_RATE.clamp(range.min_sample_rate(), range.max_sample_rate()),
            buffer_size,
        },
        format: range.sample_format(),
    })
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
}

fn choose(device: &cpal::Device, want: &AudioConfig) -> Result<Chosen, AudioError> {
    let supported: Vec<_> = device
        .supported_output_configs()
        .map_err(device_error)?
        .collect();
    let floor = if cfg!(target_arch = "wasm32") {
        WEB_MIN_BUFFER_FRAMES
    } else {
        0
    };
    pick(&supported, want, floor)
}

/// The smallest buffer a browser build asks for, in frames: about 85 ms at 48 kHz. cpal's Web
/// Audio host keeps two buffers queued and refills each from an `ended` event on the page's one
/// thread, so a buffer must outlast the longest frame the game draws; once a refill is late its
/// schedule never catches up. At the native 256 frames (5.3 ms) a browser build played almost
/// nothing.
pub(crate) const WEB_MIN_BUFFER_FRAMES: u32 = 4096;

/// The output configuration for `want` among a device's `supported` ranges: the asked channel
/// layout, else stereo, else the fewest speakers it has above two, else one; float before 16-bit; and the range holding the asked sample rate, else
/// the one nearest it, with the rate clamped into it. A device may list each rate as a range of
/// its own (cpal's Web Audio host lists every common rate from 5 512 Hz up), so the first range
/// that matches is not enough: a browser build took 5 512 Hz, below some browsers' 8 kHz floor.
///
/// `min_frames` raises the asked buffer size, for a host that needs long buffers.
fn pick(
    supported: &[SupportedStreamConfigRange],
    want: &AudioConfig,
    min_frames: u32,
) -> Result<Chosen, AudioError> {
    let frames = want.buffer_frames.max(min_frames);
    let plays = |c: &&SupportedStreamConfigRange| {
        c.channels() > 0 && matches!(c.sample_format(), SampleFormat::F32 | SampleFormat::I16)
    };
    let mut counts = vec![
        want.output.channels() as u16,
        OutputProfile::Stereo.channels() as u16,
    ];
    let own = supported.iter().filter(plays).map(|c| c.channels());
    counts.extend(own.min_by_key(|&n| (n < 2, n)));
    for channels in counts {
        let matching = supported
            .iter()
            .filter(plays)
            .filter(|c| c.channels() == channels);
        // Float first, then the range nearest the asked rate (zero when it holds it), then the
        // device's own order.
        let distance = |c: &SupportedStreamConfigRange| {
            let rate = want.sample_rate;
            if rate < c.min_sample_rate() {
                c.min_sample_rate() - rate
            } else {
                rate.saturating_sub(c.max_sample_rate())
            }
        };
        let Some(range) =
            matching.min_by_key(|c| (c.sample_format() != SampleFormat::F32, distance(c)))
        else {
            continue;
        };
        let rate = want
            .sample_rate
            .clamp(range.min_sample_rate(), range.max_sample_rate());
        let buffer_size = match range.buffer_size() {
            SupportedBufferSize::Range { min, max } if (*min..=*max).contains(&frames) => {
                BufferSize::Fixed(frames)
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
        });
    }
    Err(AudioError::Device(
        "the device has no float or 16-bit output".into(),
    ))
}

/// Builds the device's stream, which renders through `render` (an [`OutputFeed`]'s `process`)
/// and sets `lost` when the device goes away.
fn build_stream(
    device: &cpal::Device,
    chosen: &Chosen,
    mut render: impl FnMut(&mut [f32]) + Send + 'static,
    shared: Arc<RtShared>,
    lost: OutputLost,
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
    let errors = move |err: cpal::Error| {
        shared.device_errors.fetch_add(1, Ordering::Relaxed);
        if ends_the_stream(err.kind()) {
            lost.set();
        }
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

impl OutputStream for DeviceStream {
    /// Stops the output pulling samples (a browser's audio context is suspended), or starts it
    /// again.
    fn set_paused(&self, paused: bool) -> Result<(), AudioError> {
        if paused {
            self._stream.pause().map_err(device_error)
        } else {
            self._stream.play().map_err(device_error)
        }
    }

    /// Resumes a browser's audio context that is not running, as a gesture lets the page do;
    /// nothing elsewhere.
    fn resume(&self) -> Result<(), AudioError> {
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

/// The system's output devices, through cpal.
#[derive(Default)]
struct SystemHost {
    found: Option<(cpal::Device, Chosen)>,
    /// It has asked the system before.
    asked: bool,
}

/// Whether a Linux computer has neither a sound card nor a sound server, so ALSA need not be
/// asked again: it prints a page of errors each time it finds nothing.
fn no_sound_at_all() -> bool {
    if !cfg!(target_os = "linux") {
        return false;
    }
    // A card is listed as "0 [PCH ]: ..."; without any the file is missing or says so.
    let cards = std::fs::read_to_string("/proc/asound/cards").unwrap_or_default();
    let card = |line: &str| line.trim_start().starts_with(|c: char| c.is_ascii_digit());
    if cards.lines().any(card) || std::env::var_os("PULSE_SERVER").is_some() {
        return false;
    }
    let servers = ["pipewire-0", "pulse/native"];
    std::env::var_os("XDG_RUNTIME_DIR").is_none_or(|dir| {
        let dir = std::path::Path::new(&dir);
        !servers.iter().any(|server| dir.join(server).exists())
    })
}

impl OutputHost for SystemHost {
    fn find(&mut self, config: &AudioConfig) -> Result<OutputInfo, AudioError> {
        if std::mem::replace(&mut self.asked, true) && no_sound_at_all() {
            return Err(AudioError::NoDevice);
        }
        let host = cpal::default_host();
        let asked = find_device(&host, &config.output_device).ok_or(AudioError::NoDevice)?;
        // A device that was just unplugged may still be listed under its name; the system's
        // default then plays.
        let (device, chosen) = match (choose(&asked, config), host.default_output_device()) {
            (Ok(chosen), _) => (asked, chosen),
            (Err(_), Some(device)) => {
                let chosen = choose(&device, config)?;
                (device, chosen)
            }
            (Err(e), None) => return Err(e),
        };
        let info = OutputInfo {
            device: device_name(&device),
            sample_rate: chosen.config.sample_rate,
            channels: chosen.config.channels,
            buffer_frames: match chosen.config.buffer_size {
                BufferSize::Fixed(frames) => Some(frames),
                BufferSize::Default => None,
            },
        };
        self.found = Some((device, chosen));
        Ok(info)
    }

    fn start(&mut self, mut feed: OutputFeed) -> Result<Box<dyn OutputStream>, AudioError> {
        let (device, chosen) = self.found.as_ref().ok_or(AudioError::NoDevice)?;
        let (shared, lost) = (feed.shared(), feed.lost());
        let render = move |out: &mut [f32]| feed.process(out);
        let stream = build_stream(device, chosen, render, shared, lost)?;
        stream.play().map_err(device_error)?;
        Ok(Box::new(DeviceStream { _stream: stream }))
    }
}

/// Whether a stream that reported `kind` plays no more and another must be opened.
fn ends_the_stream(kind: ErrorKind) -> bool {
    matches!(
        kind,
        ErrorKind::DeviceNotAvailable | ErrorKind::HostUnavailable | ErrorKind::StreamInvalidated
    )
}

impl AudioEngine {
    /// Opens the output device named by `config.output_device` (empty, or a name not found,
    /// is the system default) and starts the audio thread. A device with other speakers or
    /// another sample rate than asked is opened as it is, and one that goes away is followed by
    /// the system's next ([`AudioEngine::open_host`]).
    ///
    /// Call [`AudioEngine::update`] each frame, or nothing starts (the client does).
    ///
    /// In a browser (wasm32) the output waits for the player's first gesture
    /// ([`AudioEngine::output_waiting`], [`AudioEngine::user_gesture`]): a page may start
    /// sound only after one, and making the audio context before it logs a warning.
    pub fn open_device(config: AudioConfig) -> Result<Self, AudioError> {
        if cfg!(target_arch = "wasm32") {
            Self::hold_host(config, SystemHost::default())
        } else {
            Self::open_host(config, SystemHost::default())
        }
    }

    /// As [`AudioEngine::open_device`] for a computer that has no output now, or none that
    /// opens: silent until one appears ([`AudioEngine::wait_for_host`]).
    pub fn wait_for_device(config: AudioConfig) -> Result<Self, AudioError> {
        let host = SystemHost {
            asked: true,
            ..SystemHost::default()
        };
        Self::wait_for_host(config, host)
    }
}

#[cfg(test)]
mod pick_tests {
    use super::*;

    fn range(
        channels: u16,
        min: u32,
        max: u32,
        format: SampleFormat,
    ) -> SupportedStreamConfigRange {
        SupportedStreamConfigRange::new(
            channels,
            min,
            max,
            SupportedBufferSize::Range { min: 64, max: 8192 },
            format,
        )
    }

    fn stereo(rate: u32) -> AudioConfig {
        AudioConfig {
            sample_rate: rate,
            output: OutputProfile::Stereo,
            ..AudioConfig::default()
        }
    }

    fn pick_at(
        ranges: &[SupportedStreamConfigRange],
        want: &AudioConfig,
    ) -> Result<Chosen, AudioError> {
        pick(ranges, want, 0)
    }

    #[test]
    fn a_browser_asks_for_a_long_buffer() {
        let ranges = [range(2, 48_000, 48_000, SampleFormat::F32)];
        let native = pick(&ranges, &stereo(48_000), 0).unwrap();
        assert_eq!(native.config.buffer_size, BufferSize::Fixed(256));
        let web = pick(&ranges, &stereo(48_000), WEB_MIN_BUFFER_FRAMES).unwrap();
        assert_eq!(
            web.config.buffer_size,
            BufferSize::Fixed(WEB_MIN_BUFFER_FRAMES)
        );
    }

    #[test]
    fn a_device_listing_each_rate_apart_gets_the_asked_rate() {
        // As cpal's Web Audio host lists them: every common rate a range of its own, lowest first.
        let ranges: Vec<_> = [5_512, 8_000, 11_025, 22_050, 44_100, 48_000, 96_000]
            .into_iter()
            .map(|r| range(2, r, r, SampleFormat::F32))
            .collect();
        let chosen = pick_at(&ranges, &stereo(48_000)).unwrap();
        assert_eq!(chosen.config.sample_rate, 48_000);
        // A rate it does not list takes the nearest.
        assert_eq!(
            pick_at(&ranges, &stereo(47_000))
                .unwrap()
                .config
                .sample_rate,
            48_000
        );
        assert_eq!(
            pick_at(&ranges, &stereo(200_000))
                .unwrap()
                .config
                .sample_rate,
            96_000
        );
    }

    #[test]
    fn a_device_without_stereo_opens_with_its_own_speakers() {
        let at = |counts: &[u16]| {
            let ranges: Vec<_> = counts
                .iter()
                .map(|&n| range(n, 48_000, 48_000, SampleFormat::F32))
                .collect();
            pick_at(&ranges, &stereo(48_000)).map(|c| c.config.channels)
        };
        assert_eq!(at(&[8, 6]).unwrap(), 6);
        assert_eq!(at(&[1]).unwrap(), 1);
        assert_eq!(at(&[1, 4]).unwrap(), 4);
        assert_eq!(at(&[8, 2, 1]).unwrap(), 2);
        assert!(at(&[]).is_err());
    }

    #[test]
    fn a_microphone_opens_at_48_khz_with_few_channels() {
        let ranges = [
            range(2, 44_100, 48_000, SampleFormat::F32),
            range(1, 8_000, 16_000, SampleFormat::F32),
            range(1, 48_000, 48_000, SampleFormat::I16),
            range(1, 48_000, 48_000, SampleFormat::U8),
        ];
        let chosen = pick_input(&ranges).unwrap();
        assert_eq!(
            (chosen.config.channels, chosen.config.sample_rate),
            (1, 48_000)
        );
        assert_eq!(chosen.format, SampleFormat::I16);
        assert_eq!(chosen.config.buffer_size, BufferSize::Fixed(480));
        // A headset's own 16 kHz is taken where there is nothing better.
        assert_eq!(
            pick_input(&ranges[1..2]).unwrap().config.sample_rate,
            16_000
        );
        assert!(pick_input(&ranges[3..]).is_err());
    }

    #[test]
    fn one_wide_range_clamps_and_float_comes_first() {
        let ranges = [
            range(2, 8_000, 192_000, SampleFormat::I16),
            range(2, 44_100, 44_100, SampleFormat::F32),
        ];
        let chosen = pick_at(&ranges, &stereo(48_000)).unwrap();
        assert_eq!(chosen.format, SampleFormat::F32);
        assert_eq!(chosen.config.sample_rate, 44_100);
        let wide = [range(2, 8_000, 192_000, SampleFormat::F32)];
        assert_eq!(
            pick_at(&wide, &stereo(48_000)).unwrap().config.sample_rate,
            48_000
        );
        assert_eq!(
            pick_at(&wide, &stereo(4_000)).unwrap().config.sample_rate,
            8_000
        );
    }
}
