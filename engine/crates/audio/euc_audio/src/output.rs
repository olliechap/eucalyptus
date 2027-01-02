//! What an engine plays on (AUD-29, AUD-30): an [`OutputHost`] finds a device and starts a
//! stream on it, and the stream pulls its samples from an [`OutputFeed`]. The feed gives a
//! device its own number of speakers and its own rate whatever the mixer renders at, and hands
//! the renderer back when its stream is dropped, so the engine can open another device and go on
//! from the same sample.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use euc_kernel::code_pin::Pinned;

use crate::ring::{channel, Consumer, Producer};
use crate::rt::{AudioRenderer, RtShared};
use crate::spatial::MAX_CHANNELS;
use crate::{AudioConfig, AudioError, OutputInfo};

/// Frames the feed renders a pass when it converts.
const PASS_FRAMES: usize = 256;

/// Finds output devices and plays on them: the system's own through cpal
/// ([`crate::AudioEngine::open_device`]), or a game's, or a test's stand-in
/// ([`crate::AudioEngine::open_host`]).
pub trait OutputHost: Send + 'static {
    /// The device to play on now and how it is opened, with a channel count and a rate near what
    /// `config` asks for. Called again after a device goes away, when it should give the next
    /// best one, and every few seconds while there is none; those calls, and the
    /// [`Self::start`] after them, come from a thread of the engine's own.
    fn find(&mut self, config: &AudioConfig) -> Result<OutputInfo, AudioError>;

    /// Starts a stream on the device the last [`Self::find`] gave. The stream calls
    /// [`OutputFeed::process`] for its samples on its own thread, and must drop `feed` when it
    /// is dropped itself.
    fn start(&mut self, feed: OutputFeed) -> Result<Box<dyn OutputStream>, AudioError>;

    euc_kernel::code_pin_method!();
}

/// A stream an [`OutputHost`] started. Dropping it stops it.
pub trait OutputStream: Send + 'static {
    /// Stops pulling samples, or starts again.
    fn set_paused(&self, paused: bool) -> Result<(), AudioError>;

    /// The player pressed a key or clicked: starts a stream a browser held back.
    fn resume(&self) -> Result<(), AudioError> {
        Ok(())
    }

    euc_kernel::code_pin_method!();
}

/// A host kept beside the pin on its code.
pub(crate) type HostRef = Pinned<Box<dyn OutputHost>>;

/// A stream kept beside the pin on its code.
pub(crate) type StreamRef = Pinned<Box<dyn OutputStream>>;

/// Starts a stream on the device `host` found last (`info`) for an engine that mixes `channels`
/// channels at `rate`. It is silent until [`FeedLink::play`].
pub(crate) fn open_stream(
    host: &mut HostRef,
    info: &OutputInfo,
    channels: usize,
    rate: u32,
    shared: &Arc<RtShared>,
) -> Result<(StreamRef, FeedLink), AudioError> {
    let (link, feed) = FeedLink::new(info, channels, rate, shared);
    let stream = host.start(feed)?;
    let pin = OutputStream::code_pin(&*stream, "the audio engine's output stream");
    Ok((Pinned::new(stream, pin), link))
}

/// Tells the engine that a stream's device has gone away. The engine then opens the next output
/// from [`crate::AudioEngine::update`]; a microphone's says so ([`crate::MicStream::is_lost`]).
#[derive(Clone)]
pub struct OutputLost(Arc<AtomicBool>);

impl OutputLost {
    pub(crate) fn new() -> Self {
        Self(Arc::default())
    }

    /// Safe on the device's thread: no lock and no allocation.
    pub fn set(&self) {
        self.0.store(true, Ordering::Release);
    }

    pub(crate) fn get(&self) -> bool {
        self.0.load(Ordering::Acquire)
    }
}

/// The place a dropped feed leaves its renderer for the engine to take.
type Home = Arc<Mutex<Option<AudioRenderer>>>;

/// The device side of an engine's sound: fills a stream's buffers. Neither locks nor allocates
/// while it plays.
pub struct OutputFeed {
    /// Brings the renderer once the stream has started; silence until then.
    rx: Consumer<AudioRenderer>,
    renderer: Option<AudioRenderer>,
    home: Home,
    lost: OutputLost,
    shared: Arc<RtShared>,
    out_channels: usize,
    /// `None` plays the renderer's frames as they are.
    convert: Option<Convert>,
}

/// Turns the mixer's frames into the device's.
struct Convert {
    in_channels: usize,
    /// Mixer frames per device frame.
    step: f64,
    /// Where the next device frame lies past `window[1]`, in mixer frames, below 1.
    at: f64,
    /// Four frames in a row of up to [`MAX_CHANNELS`] channels, for a cubic between the middle two.
    window: [[f32; MAX_CHANNELS]; 4],
    pass: Box<[f32]>,
    pass_at: usize,
}

impl Convert {
    fn new(in_channels: usize, in_rate: u32, out_rate: u32) -> Self {
        let pass = vec![0.0; PASS_FRAMES * in_channels].into_boxed_slice();
        Self {
            in_channels,
            step: f64::from(in_rate.max(1)) / f64::from(out_rate.max(1)),
            at: 0.0,
            window: [[0.0; MAX_CHANNELS]; 4],
            pass_at: pass.len(),
            pass,
        }
    }

    fn next(&mut self, renderer: &mut AudioRenderer) {
        if self.pass_at >= self.pass.len() {
            renderer.process(&mut self.pass);
            self.pass_at = 0;
        }
        self.window.rotate_left(1);
        let n = self.in_channels;
        self.window[3][..n].copy_from_slice(&self.pass[self.pass_at..self.pass_at + n]);
        self.pass_at += n;
    }

    fn process(&mut self, renderer: &mut AudioRenderer, out: &mut [f32], out_channels: usize) {
        let straight = self.step == 1.0;
        for frame in out.chunks_mut(out_channels) {
            self.at += self.step;
            while self.at >= 1.0 {
                self.at -= 1.0;
                self.next(renderer);
            }
            let mut mixed = [0.0; MAX_CHANNELS];
            for (c, to) in mixed[..self.in_channels].iter_mut().enumerate() {
                let [a, b, d, e] = [0, 1, 2, 3].map(|i| self.window[i][c]);
                *to = if straight {
                    e
                } else {
                    cubic(a, b, d, e, self.at as f32)
                };
            }
            spread(&mixed[..self.in_channels], frame);
        }
    }
}

/// The Catmull-Rom curve through `a, b, c, d`, at `t` from `b` to `c`.
pub(crate) fn cubic(a: f32, b: f32, c: f32, d: f32, t: f32) -> f32 {
    let k1 = 0.5 * (c - a);
    let k2 = a - 2.5 * b + 2.0 * c - 0.5 * d;
    let k3 = 0.5 * (d - a) + 1.5 * (b - c);
    ((k3 * t + k2) * t + k1) * t + b
}

/// One mixed frame on a device's speakers. The first channels go where they are, so stereo plays
/// on the front pair of any larger set and the rest stay silent; one speaker gets the mean of
/// left and right.
fn spread(mixed: &[f32], frame: &mut [f32]) {
    if let [one] = frame {
        *one = match mixed {
            [only] => *only,
            [left, right, ..] => 0.5 * (left + right),
            [] => 0.0,
        };
        return;
    }
    let n = mixed.len().min(frame.len());
    frame[..n].copy_from_slice(&mixed[..n]);
    frame[n..].fill(0.0);
}

impl OutputFeed {
    /// Fills `out`, interleaved at the device's channel count.
    pub fn process(&mut self, out: &mut [f32]) {
        if self.renderer.is_none() {
            self.renderer = self.rx.pop();
        }
        match (&mut self.renderer, &mut self.convert) {
            (None, _) => out.fill(0.0),
            (Some(renderer), None) => renderer.process(out),
            (Some(renderer), Some(convert)) => convert.process(renderer, out, self.out_channels),
        }
    }

    /// What the stream's error callback reports a lost device to.
    pub fn lost(&self) -> OutputLost {
        self.lost.clone()
    }

    /// What the stream's error callback counts its errors in ([`crate::AudioStats::underruns`]).
    #[cfg_attr(not(feature = "device"), allow(dead_code))]
    pub(crate) fn shared(&self) -> Arc<RtShared> {
        Arc::clone(&self.shared)
    }
}

impl Drop for OutputFeed {
    /// Not on the audio thread's clock: the stream has stopped.
    fn drop(&mut self) {
        let renderer = self.renderer.take().or_else(|| self.rx.pop());
        if renderer.is_some() {
            *self.home.lock().unwrap_or_else(PoisonError::into_inner) = renderer;
        }
    }
}

/// The engine's end of a feed.
pub(crate) struct FeedLink {
    tx: Producer<AudioRenderer>,
    home: Home,
    lost: OutputLost,
}

impl FeedLink {
    /// A feed for a device opened as `info`, playing what an engine with `in_channels` channels
    /// at `in_rate` mixes.
    pub fn new(
        info: &OutputInfo,
        in_channels: usize,
        in_rate: u32,
        shared: &Arc<RtShared>,
    ) -> (Self, OutputFeed) {
        let (tx, rx) = channel(1);
        let home = Home::default();
        let lost = OutputLost::new();
        let out_channels = usize::from(info.channels).max(1);
        let same = out_channels == in_channels && info.sample_rate == in_rate;
        let feed = OutputFeed {
            rx,
            renderer: None,
            home: Arc::clone(&home),
            lost: lost.clone(),
            shared: Arc::clone(shared),
            out_channels,
            convert: (!same).then(|| Convert::new(in_channels, in_rate, info.sample_rate)),
        };
        (Self { tx, home, lost }, feed)
    }

    /// Gives the started stream the renderer.
    pub fn play(&mut self, renderer: AudioRenderer) {
        // The ring is new and has room, so the renderer always goes in.
        let _ = self.tx.push(renderer);
    }

    pub fn is_lost(&self) -> bool {
        self.lost.get()
    }

    /// The renderer, once the feed has been dropped.
    pub fn take_back(&self) -> Option<AudioRenderer> {
        let mut home = self.home.lock().unwrap_or_else(PoisonError::into_inner);
        home.take()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stereo_goes_to_the_front_pair_of_any_speakers() {
        for speakers in [2, 4, 6, 8] {
            let mut frame = vec![9.0; speakers];
            spread(&[0.25, -0.5], &mut frame);
            assert_eq!(frame[..2], [0.25, -0.5]);
            assert!(frame[2..].iter().all(|s| *s == 0.0), "{speakers}");
        }
        let mut one = [9.0];
        spread(&[0.25, -0.5], &mut one);
        assert_eq!(one, [-0.125]);
    }

    #[test]
    fn the_curve_meets_its_points_and_keeps_a_line_straight() {
        assert_eq!(cubic(0.0, 1.0, 5.0, 2.0, 0.0), 1.0);
        assert_eq!(cubic(0.0, 1.0, 5.0, 2.0, 1.0), 5.0);
        assert!((cubic(0.0, 1.0, 2.0, 3.0, 0.25) - 1.25).abs() < 1e-6);
    }
}
