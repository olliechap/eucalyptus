//! The game side of a streamed voice (AUD-01): its decoder and the producing end of its ring.
//! Refills run on kernel jobs, or on the game thread when the engine has no job system; the
//! device thread only reads the ring.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use crate::codec::{open_decoder_held, OpusGate, StreamDecoder};
use crate::ring::{channel, ring_slots, Producer};
use crate::rt::{StreamReader, StreamSource};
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
    /// The ring's and scratch buffer's bytes, charged to the audio memory budget while the
    /// stream is open (AUD-15).
    bytes: u64,
}

/// The ring frames a stream at `sample_rate` keeps for a lead of `buffer_ms`.
fn ring_frames(sample_rate: u32, buffer_ms: u32) -> usize {
    (u64::from(sample_rate) * u64::from(buffer_ms) / 1000).max(1) as usize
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
    /// The bytes a stream of `channels` at `sample_rate` holds with a lead of `buffer_ms`:
    /// its ring and its decode scratch, as `f32`.
    pub fn bytes_for(channels: usize, sample_rate: u32, buffer_ms: u32) -> u64 {
        // The ring's slots as `channel` allocates them (a power of two), and the scratch.
        let samples =
            ring_slots(ring_frames(sample_rate, buffer_ms) * channels) + CHUNK_FRAMES * channels;
        samples as u64 * std::mem::size_of::<f32>() as u64
    }

    /// The bytes this stream holds, as [`StreamFeed::bytes_for`] counted them.
    pub fn bytes(&self) -> u64 {
        self.bytes
    }

    /// A stream of `source` from frame `start`, and the audio thread's end of it. It is filled
    /// before this returns when `fill_now`; otherwise by its first claimed refill.
    #[allow(clippy::too_many_arguments)]
    pub fn open(
        source: &StreamSource,
        start: u64,
        looping: bool,
        loop_start: u64,
        buffer_ms: u32,
        gate: Option<&OpusGate>,
        fill_now: bool,
    ) -> Result<(Arc<Self>, StreamReader), AudioError> {
        let mut decoder = match source {
            StreamSource::Encoded(bytes) => open_decoder_held(Arc::clone(bytes), gate)?,
            StreamSource::Made(made) => made.decoder(),
        };
        let format = decoder.format();
        decoder.seek(start)?;
        let target_frames = ring_frames(format.sample_rate, buffer_ms);
        // A decoder that answers later (a browser's WebCodecs, AUD-20) decodes a ring ahead.
        decoder.set_lead(target_frames)?;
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
            busy: AtomicBool::new(fill_now),
            ended: Arc::clone(&ended),
            target_frames,
            bytes: Self::bytes_for(format.channels, format.sample_rate, buffer_ms),
        });
        if fill_now {
            feed.refill();
        }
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

    /// Decodes until the ring is full, the media ends or the decoder has nothing more yet; a
    /// looping stream seeks back to its loop start, so the audio thread sees one unbroken run
    /// of frames.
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
                // Frames still being decoded, by a decoder that answers later: the next refill
                // takes them, and the audio thread meets an underrun if they come too late.
                Ok(0) if fill.decoder.waiting() => return,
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codec::{encode_media, MediaCodec};

    /// `bytes_for` is what `open` allocates: the ring's slots and the scratch, at rates and
    /// leads where the power-of-two rounding differs a lot (AUD-15).
    #[test]
    fn a_feeds_bytes_are_its_real_allocation() {
        for (rate, channels, buffer_ms) in [
            (48_000, 2, 500),
            (44_100, 1, 250),
            (8_000, 2, 1000),
            (192_000, 2, 120),
            (32_000, 1, 2000),
        ] {
            let pcm = vec![0.0f32; 4096 * channels];
            let media: Arc<[u8]> = encode_media(MediaCodec::Pcm16, &pcm, channels, rate)
                .unwrap()
                .into();
            let media = StreamSource::Encoded(media);
            let (feed, _reader) =
                StreamFeed::open(&media, 0, false, 0, buffer_ms, None, true).unwrap();
            let fill = feed.fill.lock().unwrap();
            let slots = fill.frames.slots() + fill.scratch.capacity();
            let real = (slots * std::mem::size_of::<f32>()) as u64;
            assert_eq!(feed.bytes(), real, "{rate} Hz x{channels}, {buffer_ms} ms");
            assert_eq!(StreamFeed::bytes_for(channels, rate, buffer_ms), real);
        }
    }
}
