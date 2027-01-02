//! Sound a game makes as it plays (AUD-27): a [`SoundSource`] the engine pulls samples from, as
//! it does a streamed file, and [`LiveSound`], a queue the game pushes samples into. A sound
//! made whole beforehand needs neither: [`crate::AudioEngine::load_media`] takes its samples.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex, PoisonError};

use euc_kernel::code_pin::{CodePin, Pinned};

use crate::codec::{MediaCodec, StreamDecoder, StreamFormat};
use crate::AudioError;

/// Frames a source without an end is said to have: over a thousand years, and whole in an `f64`.
const ENDLESS_FRAMES: u64 = 1 << 52;

/// Makes the samples of one playing voice: a synthesiser, a decoder for a format of the game's
/// own, a voice line put together from words. It runs on kernel jobs, the game thread or, while a
/// device plays, the thread the engine keeps streams filled from, never
/// on the audio device's thread, so it may allocate and take its time as long as it keeps ahead
/// of [`crate::AudioConfig::stream_buffer_ms`].
pub trait SoundSource: Send + 'static {
    /// Fills `out` with interleaved samples from -1 to 1, whole frames only, and returns the
    /// frames written. 0 is the end of the sound, unless [`Self::waiting`] says otherwise. The
    /// samples must not depend on how long `out` is.
    fn read(&mut self, out: &mut [f32]) -> usize;

    /// The next read starts at `frame`: 0 when a looping sound starts over, and where the sound
    /// has got to when a voice that went unheard is heard again.
    fn seek(&mut self, frame: u64);

    /// After [`Self::read`] gave no frames: true when more will come. The voice plays silence
    /// until then.
    fn waiting(&self) -> bool {
        false
    }

    /// How far ahead of what is heard the source is read, in milliseconds, when that must be less
    /// than [`crate::AudioConfig::stream_buffer_ms`]: a live voice, which would otherwise be
    /// asked for what nobody has said yet. At least 20; asked once, when a voice starts.
    fn lead_ms(&self) -> Option<u32> {
        None
    }

    euc_kernel::code_pin_method!();
}

/// The shape of a [`SoundSource`]'s samples.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SourceFormat {
    /// 1 or 2.
    pub channels: usize,
    pub sample_rate: u32,
    /// How long the sound is, in frames. `None` when it goes on until its voice is stopped or
    /// it reads no more.
    pub frames: Option<u64>,
}

/// What opens a voice's own [`SoundSource`].
type Open = Box<dyn Fn() -> Box<dyn SoundSource> + Send + Sync>;

/// Media made of a game's source: each voice that plays it opens one.
pub(crate) struct GameSource {
    pub format: SourceFormat,
    /// Bytes the media holds itself, charged to the audio memory budget.
    pub bytes: u64,
    pub open: Pinned<Open>,
}

impl std::fmt::Debug for GameSource {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GameSource")
            .field("format", &self.format)
            .finish_non_exhaustive()
    }
}

impl GameSource {
    /// Pins `open`'s code, which the media keeps for as long as it is loaded.
    pub fn new(
        format: SourceFormat,
        bytes: u64,
        open: impl Fn() -> Box<dyn SoundSource> + Send + Sync + 'static,
    ) -> Result<Self, AudioError> {
        if !(1..=2).contains(&format.channels) || format.sample_rate == 0 {
            return Err(AudioError::Config(
                "a sound source must have 1 or 2 channels and a sample rate".into(),
            ));
        }
        Ok(Self {
            format,
            bytes,
            open: pinned(open),
        })
    }

    pub fn frames(&self) -> u64 {
        self.format
            .frames
            .unwrap_or(ENDLESS_FRAMES)
            .min(ENDLESS_FRAMES)
    }

    pub fn decoder(&self) -> Box<dyn StreamDecoder> {
        let source = (self.open)();
        let pin = SoundSource::code_pin(&*source, "a voice's sound source");
        Box::new(SourceDecoder {
            source: Pinned::new(source, pin),
            format: StreamFormat {
                // What it is decoded to; nothing reads a source's codec.
                codec: MediaCodec::Pcm16,
                channels: self.format.channels,
                sample_rate: self.format.sample_rate,
                frames: self.frames(),
            },
        })
    }
}

/// `open` boxed beside a pin on its own type, taken here where the type is still known.
fn pinned<F: Fn() -> Box<dyn SoundSource> + Send + Sync + 'static>(open: F) -> Pinned<Open> {
    let pin = CodePin::of_type::<F>("a sound source's opener");
    Pinned::new(Box::new(open), pin)
}

/// A game's source as the engine's streams read it.
struct SourceDecoder {
    source: Pinned<Box<dyn SoundSource>>,
    format: StreamFormat,
}

impl StreamDecoder for SourceDecoder {
    fn format(&self) -> StreamFormat {
        self.format
    }

    fn decode(&mut self, out: &mut [f32]) -> Result<usize, AudioError> {
        let frames = self.source.read(out).min(out.len() / self.format.channels);
        // One sample that is no number would stay in every filter after it.
        for s in &mut out[..frames * self.format.channels] {
            if !s.is_finite() {
                *s = 0.0;
            }
        }
        Ok(frames)
    }

    fn seek(&mut self, frame: u64) -> Result<(), AudioError> {
        self.source.seek(frame);
        Ok(())
    }

    fn waiting(&self) -> bool {
        self.source.waiting()
    }

    fn lead_ms(&self) -> Option<u32> {
        self.source.lead_ms()
    }
}

/// The samples pushed and not yet played.
struct Queue {
    samples: VecDeque<f32>,
    /// Samples it holds at most.
    room: usize,
    closed: bool,
}

/// The game's end of a sound it feeds as it plays ([`crate::AudioEngine::load_live_sound`]):
/// [`LiveSound::push`] samples as they are made, some each frame, and the sound's voice plays
/// them in order. With none left it plays silence and goes on when more come. Clones feed the
/// same sound, from any thread.
#[derive(Clone)]
pub struct LiveSound {
    queue: Arc<Mutex<Queue>>,
    channels: usize,
}

impl LiveSound {
    pub(crate) fn new(channels: usize, room_frames: usize) -> Self {
        let room = room_frames * channels;
        Self {
            queue: Arc::new(Mutex::new(Queue {
                samples: VecDeque::with_capacity(room),
                room,
                closed: false,
            })),
            channels,
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Queue> {
        self.queue.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Adds interleaved samples to the end, whole frames only, and returns the frames taken:
    /// fewer than given when the queue is full, and none once it is closed.
    pub fn push(&self, samples: &[f32]) -> usize {
        let mut queue = self.lock();
        if queue.closed {
            return 0;
        }
        let frames =
            (samples.len() / self.channels).min((queue.room - queue.samples.len()) / self.channels);
        queue.samples.extend(&samples[..frames * self.channels]);
        frames
    }

    /// Frames pushed that no voice has taken yet. A voice takes up to
    /// [`crate::AudioConfig::stream_buffer_ms`] ahead of what is heard.
    pub fn queued(&self) -> usize {
        self.lock().samples.len() / self.channels
    }

    /// No more will be pushed: the voice ends once it has played what is queued.
    pub fn close(&self) {
        self.lock().closed = true;
    }
}

impl SoundSource for LiveSound {
    fn read(&mut self, out: &mut [f32]) -> usize {
        let mut queue = self.lock();
        let frames = (out.len() / self.channels).min(queue.samples.len() / self.channels);
        for (to, from) in out
            .iter_mut()
            .zip(queue.samples.drain(..frames * self.channels))
        {
            *to = from;
        }
        frames
    }

    /// What was played is gone, so it goes on from the queue.
    fn seek(&mut self, _frame: u64) {}

    fn waiting(&self) -> bool {
        // What was pushed just before the close is still to come, though the last read was empty.
        let queue = self.lock();
        !queue.closed || !queue.samples.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A push and a close that land between a voice's empty read and its question whether more
    /// is coming: what was pushed is still to come.
    #[test]
    fn a_live_sound_closed_right_after_a_push_keeps_its_end() {
        let game = LiveSound::new(1, 100);
        let mut voice = game.clone();
        let mut out = [0.0; 8];
        assert_eq!(voice.read(&mut out), 0);
        assert_eq!(game.push(&[0.5; 3]), 3);
        game.close();
        assert!(voice.waiting());
        assert_eq!(voice.read(&mut out), 3);
        assert!(!voice.waiting());
    }

    #[test]
    fn a_source_pins_its_opener_and_each_voices_code() {
        struct Quiet;
        impl SoundSource for Quiet {
            fn read(&mut self, _: &mut [f32]) -> usize {
                0
            }
            fn seek(&mut self, _: u64) {}
        }
        let format = SourceFormat {
            channels: 1,
            sample_rate: 48_000,
            frames: None,
        };
        let media = GameSource::new(format, 0, || Box::new(Quiet) as _).unwrap();
        let of_type = CodePin::of_type::<Quiet>("the same type");
        assert_ne!(media.open.pin().addr(), 0);
        let source = (media.open)();
        let pin = SoundSource::code_pin(&*source, "a voice");
        assert_eq!(pin.addr(), of_type.addr());
    }
}
