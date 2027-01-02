//! Microphone input (AUD-09): a [`MicStream`] gives the game the player's voice as 48 kHz mono
//! samples, whatever the device records at. The device's thread only mixes its channels down and
//! puts them in a ring; the game reads them in its frame.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use crate::ring::{channel, Consumer, Producer};
use crate::{AudioError, OutputLost};

/// What [`MicStream::read`] gives: samples a second, one channel.
pub const MIC_RATE: u32 = 48_000;
/// How much sound waits for a game that does not read, in milliseconds. What comes after is
/// dropped and counted.
const ROOM_MS: u64 = 1_000;

struct MicShared {
    lost: OutputLost,
    dropped: AtomicU64,
}

/// The recording end: a device's callback, or a game that has its own input, pushes what it
/// records. Neither locks nor allocates.
pub struct MicFeed {
    tx: Producer<f32>,
    channels: usize,
    shared: Arc<MicShared>,
}

impl MicFeed {
    /// Adds interleaved samples, as they were recorded.
    pub fn push(&mut self, samples: &[f32]) {
        let share = 1.0 / self.channels as f32;
        for frame in samples.chunks_exact(self.channels) {
            let mono = frame.iter().sum::<f32>() * share;
            let mono = if mono.is_finite() { mono } else { 0.0 };
            if self.tx.push(mono).is_err() {
                self.shared.dropped.fetch_add(1, Ordering::Relaxed);
            }
        }
    }

    /// What the device's error callback reports to when the device goes away.
    pub fn lost(&self) -> OutputLost {
        self.shared.lost.clone()
    }
}

/// An open microphone. Dropping it closes the device, and the system's "recording" sign goes
/// away with it, so keep one only while the player may talk.
pub struct MicStream {
    rx: Consumer<f32>,
    shared: Arc<MicShared>,
    resample: Resample,
    name: String,
    /// Dropped with the stream, which stops the device.
    _device: Option<Box<dyn Send>>,
}

impl MicStream {
    /// A microphone with no device behind it: push what it records into the [`MicFeed`]. For a
    /// game that has its own input, and for tests.
    pub fn fed(sample_rate: u32, channels: usize) -> Result<(Self, MicFeed), AudioError> {
        if !(8_000..=192_000).contains(&sample_rate) || !(1..=64).contains(&channels) {
            return Err(AudioError::Config(format!(
                "a microphone at {sample_rate} Hz with {channels} channels"
            )));
        }
        let (tx, rx) = channel((u64::from(sample_rate) * ROOM_MS / 1_000) as usize);
        let shared = Arc::new(MicShared {
            lost: OutputLost::new(),
            dropped: AtomicU64::new(0),
        });
        let feed = MicFeed {
            tx,
            channels,
            shared: Arc::clone(&shared),
        };
        let stream = Self {
            rx,
            shared,
            resample: Resample::new(sample_rate),
            name: String::new(),
            _device: None,
        };
        Ok((stream, feed))
    }

    #[cfg(feature = "device")]
    pub(crate) fn on_device(mut self, name: String, device: Box<dyn Send>) -> Self {
        self.name = name;
        self._device = Some(device);
        self
    }

    /// The device's name; empty for a fed one.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// Adds everything recorded since the last call to `out`, and returns the samples added.
    pub fn read(&mut self, out: &mut Vec<f32>) -> usize {
        let before = out.len();
        // What is there now: a device that records faster than this reads cannot hold it here.
        for _ in 0..self.rx.len() {
            let Some(sample) = self.rx.pop() else { break };
            self.resample.push(sample, out);
        }
        out.len() - before
    }

    /// The device went away (unplugged, or the system took it back). Open another.
    pub fn is_lost(&self) -> bool {
        self.shared.lost.get()
    }

    /// Samples dropped because the game did not read for a second or more.
    pub fn dropped(&self) -> u64 {
        self.shared.dropped.load(Ordering::Relaxed)
    }
}

/// From the device's rate to [`MIC_RATE`]: a cubic between samples on the way up, and on the
/// way down the mean of the samples each one covers, which keeps what speech has and folds little
/// back from above 24 kHz.
struct Resample {
    /// Device samples for one of ours.
    step: f64,
    /// Up: where the next sample lies past `window[1]`. Down: how much of the next one is filled.
    at: f64,
    sum: f64,
    window: [f32; 4],
}

impl Resample {
    fn new(rate: u32) -> Self {
        Self {
            step: f64::from(rate) / f64::from(MIC_RATE),
            at: 0.0,
            sum: 0.0,
            window: [0.0; 4],
        }
    }

    fn push(&mut self, sample: f32, out: &mut Vec<f32>) {
        if self.step == 1.0 {
            out.push(sample);
        } else if self.step < 1.0 {
            self.window.rotate_left(1);
            self.window[3] = sample;
            let [a, b, c, d] = self.window;
            while self.at < 1.0 {
                out.push(crate::output::cubic(a, b, c, d, self.at as f32));
                self.at += self.step;
            }
            self.at -= 1.0;
        } else {
            // `at` of `step` device samples are in `sum`.
            let share = (self.step - self.at).min(1.0);
            self.sum += f64::from(sample) * share;
            self.at += share;
            if self.at >= self.step - 1e-9 {
                out.push((self.sum / self.step) as f32);
                let rest = 1.0 - share;
                self.sum = f64::from(sample) * rest;
                self.at = rest;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A second of a 440 Hz tone recorded at `rate` in blocks, as read at 48 kHz.
    fn recorded(rate: u32, channels: usize) -> Vec<f32> {
        let (mut mic, mut feed) = MicStream::fed(rate, channels).unwrap();
        let mut out = Vec::new();
        for block in 0..100 {
            let n = rate as usize / 100;
            let samples: Vec<f32> = (0..n)
                .flat_map(|i| {
                    let t = (block * n + i) as f32 / rate as f32;
                    let s = 0.5 * (t * 440.0 * std::f32::consts::TAU).sin();
                    std::iter::repeat_n(s, channels)
                })
                .collect();
            feed.push(&samples);
            mic.read(&mut out);
        }
        out
    }

    #[test]
    fn every_device_rate_reads_as_the_same_tone() {
        for rate in [8_000, 16_000, 44_100, 48_000, 96_000, 192_000] {
            let out = recorded(rate, 2);
            assert!(out.len().abs_diff(48_000) <= 8, "{rate}: {}", out.len());
            let crossings = out.windows(2).filter(|w| w[0] <= 0.0 && w[1] > 0.0).count();
            assert!(crossings.abs_diff(440) <= 1, "{rate}: {crossings}");
            let loudness = out.iter().map(|s| s * s).sum::<f32>() / out.len() as f32;
            assert!(
                (loudness.sqrt() - 0.3535).abs() < 0.01,
                "{rate}: {loudness}"
            );
        }
    }

    #[test]
    fn a_game_that_does_not_read_loses_the_end_and_is_told() {
        let (mut mic, mut feed) = MicStream::fed(48_000, 1).unwrap();
        feed.push(&vec![0.1; 100_000]);
        let mut out = Vec::new();
        let read = mic.read(&mut out);
        assert!((48_000..100_000).contains(&read));
        assert_eq!(mic.dropped(), 100_000 - read as u64);
        feed.push(&[f32::NAN, 0.2]);
        mic.read(&mut out);
        assert_eq!(out[read..], [0.0, 0.2]);
        assert!(!mic.is_lost());
        feed.lost().set();
        assert!(mic.is_lost());
        assert!(MicStream::fed(0, 1).is_err() && MicStream::fed(48_000, 0).is_err());
    }
}
