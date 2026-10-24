//! The game side of a streamed voice (AUD-01): its decoder and the producing end of its ring.
//! Refills run on kernel jobs, or on the game thread when the engine has no job system; the
//! device thread only reads the ring.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use crate::codec::{open_decoder, StreamDecoder};
use crate::ring::{channel, Producer};
use crate::rt::StreamReader;
use crate::AudioError;

/// Frames decoded per call into the scratch buffer.
const CHUNK_FRAMES: usize = 1024;

pub(crate) struct StreamFeed {
    fill: Mutex<Fill>,
    /// A refill is queued or running. Only then does a job hold `fill`.
    busy: AtomicBool,
    ended: Arc<AtomicBool>,
    /// The lead the ring is sized for, in frames.
    target_frames: usize,
}

struct Fill {
    decoder: Box<dyn StreamDecoder>,
    frames: Producer<f32>,
    scratch: Vec<f32>,
    channels: usize,
    looping: bool,
    loop_start: u64,
}

impl StreamFeed {
    /// A stream of `bytes` from frame `start`, filled before it returns, and the audio
    /// thread's end of it.
    pub fn open(
        bytes: &Arc<[u8]>,
        start: u64,
        looping: bool,
        loop_start: u64,
        buffer_ms: u32,
    ) -> Result<(Arc<Self>, StreamReader), AudioError> {
        let mut decoder = open_decoder(Arc::clone(bytes))?;
        let format = decoder.format();
        decoder.seek(start)?;
        let target_frames =
            (u64::from(format.sample_rate) * u64::from(buffer_ms) / 1000).max(1) as usize;
        let (producer, consumer) = channel(target_frames * format.channels);
        let ended = Arc::new(AtomicBool::new(false));
        let feed = Arc::new(Self {
            fill: Mutex::new(Fill {
                decoder,
                frames: producer,
                scratch: vec![0.0; CHUNK_FRAMES * format.channels],
                channels: format.channels,
                looping,
                loop_start,
            }),
            busy: AtomicBool::new(true),
            ended: Arc::clone(&ended),
            target_frames,
        });
        feed.refill();
        Ok((
            feed,
            StreamReader {
                frames: consumer,
                ended,
            },
        ))
    }

    /// Claims the next refill when the ring has fallen a fifth below its target and none is
    /// queued. The caller then runs [`StreamFeed::refill`], on a job or inline.
    pub fn claim_refill(&self) -> bool {
        if self.ended.load(Ordering::Acquire) || self.busy.load(Ordering::Acquire) {
            return false;
        }
        let lead = {
            let fill = self.fill.lock().unwrap_or_else(PoisonError::into_inner);
            fill.frames.len() / fill.channels
        };
        if lead >= self.target_frames - self.target_frames / 5 {
            return false;
        }
        self.busy.store(true, Ordering::Release);
        true
    }

    /// Decodes until the ring is full or the media ends; a looping stream seeks back to its
    /// loop start, so the audio thread sees one unbroken run of frames.
    pub fn refill(&self) {
        struct Done<'a>(&'a AtomicBool);
        impl Drop for Done<'_> {
            fn drop(&mut self) {
                self.0.store(false, Ordering::Release);
            }
        }
        let _done = Done(&self.busy);
        let mut fill = self.fill.lock().unwrap_or_else(PoisonError::into_inner);
        let fill = &mut *fill;
        let mut restarted = false;
        loop {
            let room = fill.frames.free() / fill.channels;
            if room == 0 {
                return;
            }
            let n = room.min(CHUNK_FRAMES) * fill.channels;
            let decoded = match fill.decoder.decode(&mut fill.scratch[..n]) {
                Ok(0)
                    if fill.looping && !restarted && fill.decoder.seek(fill.loop_start).is_ok() =>
                {
                    // Once per empty pass, so media with nothing after its loop start ends.
                    restarted = true;
                    continue;
                }
                Ok(0) | Err(_) => {
                    self.ended.store(true, Ordering::Release);
                    return;
                }
                Ok(frames) => frames,
            };
            restarted = false;
            fill.frames
                .push_slice(&fill.scratch[..decoded * fill.channels]);
        }
    }
}
