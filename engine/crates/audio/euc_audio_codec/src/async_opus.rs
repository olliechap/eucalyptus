//! Opus media decoded by a decoder that answers later (AUD-20): the browser's WebCodecs
//! `AudioDecoder`, which takes packets now and hands their samples back on a later turn of the
//! page's event loop. [`AsyncOpus`] walks the same `EAM1` Opus media as the libopus
//! [`crate::OpusStream`] (packets, pre-skip, seek pre-roll, prepared loop entries) and keeps the
//! decoder fed a lead ahead of what has been read, so a stream ring that drains at the mixer's
//! rate finds its next frames already decoded. Until they arrive [`AsyncOpus::decode`] returns
//! no frames while [`AsyncOpus::waiting`] says the media has not ended; the reader treats that as
//! a slow refill, not as the end.
//!
//! The decoder sits behind [`PacketDecoder`], so the same walk runs over WebCodecs in a browser
//! and over [`HeldOpus`] (libopus, answering only when a test lets it) natively.

use std::collections::VecDeque;
use std::sync::Arc;

use crate::opus_media::{u16_at, OpusInfo};
use crate::{
    bad, CodecError, FRAME_SAMPLES, LOOP_ENTRY_PREROLL_PACKETS, OPUS_RATE, SEEK_PREROLL_PACKETS,
};

/// A decoder that takes Opus packets now and returns their samples later.
pub trait PacketDecoder {
    /// Queues `packet`, packet `index` of the media, a checked 20 ms frame in the media's
    /// channels. Packets come in order from the last [`PacketDecoder::reset`].
    fn submit(&mut self, index: u64, packet: &[u8]) -> Result<(), CodecError>;
    /// Moves every packet decoded since the last call to `out`, in the order they were
    /// submitted, as `(index, interleaved samples)`: [`FRAME_SAMPLES`] frames each.
    fn collect(&mut self, out: &mut VecDeque<(u64, Vec<f32>)>) -> Result<(), CodecError>;
    /// Forgets every packet submitted and not yet collected, and the decoder's state, so the
    /// next packet decodes as the first after a seek.
    fn reset(&mut self) -> Result<(), CodecError>;
}

/// The 48 kHz samples a channel of `packet` holds and whether it is stereo, from its table of
/// contents (RFC 6716 section 3.1), or `None` for a packet too short to say.
pub fn packet_shape(packet: &[u8]) -> Option<(usize, bool)> {
    let toc = *packet.first()?;
    let config = usize::from(toc >> 3);
    let frame = match config {
        0..=11 => [480, 960, 1920, 2880][config % 4],
        12..=15 => [480, 960][config % 2],
        _ => [120, 240, 480, 960][config % 4],
    };
    let frames = match toc & 3 {
        0 => 1,
        1 | 2 => 2,
        _ => usize::from(*packet.get(1)? & 0x3f),
    };
    Some((frame * frames, toc & 4 != 0))
}

/// Opus media decoded through a [`PacketDecoder`], seeking to the sample.
pub struct AsyncOpus<D> {
    bytes: Arc<[u8]>,
    info: OpusInfo,
    decoder: D,
    /// Decoded packets not yet read, from `next_out`; the front from frame `read`.
    ready: VecDeque<(u64, Vec<f32>)>,
    read: usize,
    /// The next packet the output needs.
    next_out: u64,
    /// The next packet to submit and the byte offset of its length prefix.
    next_in: u64,
    next_in_at: usize,
    /// Decoded frames still to drop before output starts (pre-skip and seek pre-roll).
    discard: u64,
    /// The next output frame.
    at: u64,
    /// Frames the decoder is kept ahead of the output: submitted and not yet read.
    lead: usize,
}

impl<D> std::fmt::Debug for AsyncOpus<D> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AsyncOpus")
            .field("info", &self.info)
            .field("at", &self.at)
            .field("next_in", &self.next_in)
            .field("next_out", &self.next_out)
            .finish_non_exhaustive()
    }
}

/// The lead a stream keeps when none is set: one second.
pub const DEFAULT_LEAD_FRAMES: usize = OPUS_RATE as usize;

impl<D: PacketDecoder> AsyncOpus<D> {
    /// Opus media over `decoder`, from frame 0, with its first lead submitted.
    pub fn with_decoder(bytes: Arc<[u8]>, decoder: D) -> Result<Self, CodecError> {
        let info = OpusInfo::parse(&bytes)?;
        let mut stream = Self {
            bytes,
            info,
            decoder,
            ready: VecDeque::new(),
            read: 0,
            next_out: 0,
            next_in: 0,
            next_in_at: 0,
            discard: 0,
            at: 0,
            lead: DEFAULT_LEAD_FRAMES,
        };
        stream.seek(0)?;
        Ok(stream)
    }

    pub fn info(&self) -> OpusInfo {
        self.info
    }

    /// The decoder this stream feeds.
    pub fn decoder_mut(&mut self) -> &mut D {
        &mut self.decoder
    }

    /// Keeps at least `frames` submitted ahead of what has been read (at least one packet).
    /// A stream sets it to its ring's length, so the decoder runs a ring ahead of the mixer.
    pub fn set_lead(&mut self, frames: usize) -> Result<(), CodecError> {
        self.lead = frames.max(1);
        self.feed()
    }

    /// Whether the media has frames still to come: after [`AsyncOpus::decode`] returned none,
    /// `true` means they are being decoded, not that the media ended.
    pub fn waiting(&self) -> bool {
        self.at < self.info.frames
    }

    /// The next decode starts at `frame`, to the sample. Everything in flight is dropped.
    pub fn seek(&mut self, frame: u64) -> Result<(), CodecError> {
        let frame = frame.min(self.info.frames);
        let skip = u64::from(self.info.pre_skip);
        let target = (frame + skip) / FRAME_SAMPLES as u64;
        let preroll = if self.info.loop_entry_prepared && Some(frame) == self.info.loop_start {
            LOOP_ENTRY_PREROLL_PACKETS
        } else {
            SEEK_PREROLL_PACKETS
        };
        let start = target.saturating_sub(preroll);
        self.decoder.reset()?;
        self.ready.clear();
        self.read = 0;
        self.next_out = start;
        self.next_in = start;
        self.next_in_at = if start < u64::from(self.info.packet_count) {
            self.info.packet_at(&self.bytes, start)
        } else {
            self.bytes.len()
        };
        self.discard = frame + skip - start * FRAME_SAMPLES as u64;
        self.at = frame;
        self.feed()
    }

    /// Fills `out` with the interleaved samples decoded so far, whole frames only, and returns
    /// the frames written. `Ok(0)` is the end of the media when [`AsyncOpus::waiting`] is
    /// `false`, and otherwise means the decoder has not answered yet.
    pub fn decode(&mut self, out: &mut [f32]) -> Result<usize, CodecError> {
        let channels = self.info.channels;
        if out.len() < channels && self.at < self.info.frames {
            return Err(bad("the buffer holds less than one frame"));
        }
        self.decoder.collect(&mut self.ready)?;
        let want = ((out.len() / channels) as u64).min(self.info.frames - self.at) as usize;
        let mut done = 0;
        while done < want {
            let Some((index, pcm)) = self.ready.front() else {
                break;
            };
            if *index != self.next_out || pcm.len() != FRAME_SAMPLES * channels {
                return Err(bad("the Opus decoder answered out of order"));
            }
            if self.read == 0 && self.discard > 0 {
                let dropped = self.discard.min(FRAME_SAMPLES as u64) as usize;
                self.discard -= dropped as u64;
                self.read = dropped;
            }
            let n = (FRAME_SAMPLES - self.read).min(want - done);
            out[done * channels..(done + n) * channels]
                .copy_from_slice(&pcm[self.read * channels..(self.read + n) * channels]);
            self.read += n;
            done += n;
            self.at += n as u64;
            if self.read == FRAME_SAMPLES {
                self.ready.pop_front();
                self.read = 0;
                self.next_out += 1;
            }
        }
        self.feed()?;
        Ok(done)
    }

    /// Submits packets until the lead is covered or the media's packets run out.
    fn feed(&mut self) -> Result<(), CodecError> {
        let packets = u64::from(self.info.packet_count);
        while self.next_in < packets
            && ((self.next_in - self.next_out) as usize * FRAME_SAMPLES).saturating_sub(self.read)
                < self.lead
        {
            let at = self.next_in_at;
            let len = usize::from(u16_at(&self.bytes, at));
            let packet = &self.bytes[at + 2..at + 2 + len];
            let stereo = self.info.channels == 2;
            if packet_shape(packet) != Some((FRAME_SAMPLES, stereo)) {
                return Err(bad(
                    "an Opus packet is not one 20 ms frame in the media's channels",
                ));
            }
            self.decoder.submit(self.next_in, packet)?;
            self.next_in += 1;
            self.next_in_at = at + 2 + len;
        }
        Ok(())
    }

    /// Packets submitted and not yet read.
    pub fn in_flight(&self) -> u64 {
        self.next_in - self.next_out
    }
}

/// A [`PacketDecoder`] over libopus that answers only as far as a test lets it: packets
/// decode when submitted, and [`HeldOpus::release`] lets the next ones out, as a browser's
/// event loop lets WebCodecs' outputs out between frames. For tests and tools.
#[cfg(all(feature = "opus", not(target_arch = "wasm32")))]
#[doc(hidden)]
pub struct HeldOpus {
    decoder: opus::Decoder,
    channels: usize,
    held: VecDeque<(u64, Vec<f32>)>,
    /// Packets that may still be let out; shared, so a test can release them through a boxed
    /// stream.
    allowed: Arc<std::sync::atomic::AtomicU64>,
    /// Packets submitted, for tests that check the lead.
    pub submitted: u64,
}

#[cfg(all(feature = "opus", not(target_arch = "wasm32")))]
impl HeldOpus {
    pub fn new(channels: usize) -> Result<Self, CodecError> {
        Self::with_gate(channels, Arc::default())
    }

    /// Answers as far as `gate` allows: each packet let out takes one from it.
    pub fn with_gate(
        channels: usize,
        gate: Arc<std::sync::atomic::AtomicU64>,
    ) -> Result<Self, CodecError> {
        let layout = if channels == 2 {
            opus::Channels::Stereo
        } else {
            opus::Channels::Mono
        };
        let opus_error = |e: opus::Error| bad(format!("Opus: {}", e.description()));
        let mut decoder = opus::Decoder::new(OPUS_RATE, layout).map_err(opus_error)?;
        decoder
            .set_phase_inversion_disabled(true)
            .map_err(opus_error)?;
        Ok(Self {
            decoder,
            channels,
            held: VecDeque::new(),
            allowed: gate,
            submitted: 0,
        })
    }

    /// The count of packets still allowed out, which [`HeldOpus::release`] raises.
    pub fn gate(&self) -> Arc<std::sync::atomic::AtomicU64> {
        Arc::clone(&self.allowed)
    }

    /// Lets `packets` more decoded packets out.
    pub fn release(&self, packets: u64) {
        self.allowed
            .fetch_add(packets, std::sync::atomic::Ordering::Relaxed);
    }
}

#[cfg(all(feature = "opus", not(target_arch = "wasm32")))]
impl PacketDecoder for HeldOpus {
    fn submit(&mut self, index: u64, packet: &[u8]) -> Result<(), CodecError> {
        let mut pcm = vec![0.0; FRAME_SAMPLES * self.channels];
        let n = self
            .decoder
            .decode_float(packet, &mut pcm, false)
            .map_err(|e| bad(format!("Opus: {}", e.description())))?;
        if n != FRAME_SAMPLES {
            return Err(bad("an Opus packet decoded to the wrong length"));
        }
        self.held.push_back((index, pcm));
        self.submitted += 1;
        Ok(())
    }

    fn collect(&mut self, out: &mut VecDeque<(u64, Vec<f32>)>) -> Result<(), CodecError> {
        use std::sync::atomic::Ordering;
        while !self.held.is_empty() {
            let allowed = self.allowed.load(Ordering::Relaxed);
            if allowed == 0 {
                break;
            }
            self.allowed.store(allowed - 1, Ordering::Relaxed);
            out.extend(self.held.pop_front());
        }
        Ok(())
    }

    fn reset(&mut self) -> Result<(), CodecError> {
        self.held.clear();
        self.decoder
            .reset_state()
            .map_err(|e| bad(format!("Opus: {}", e.description())))
    }
}
