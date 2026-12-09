//! Opus media (APIPE-08): raw 20 ms packets at 48 kHz in `EAM1`, codec id 2, with a 32-byte
//! extension and a seek index (decision record section 9).
//!
//! ```text
//! 0   EAM1 header (20 B): sample_rate 48000, frames = output frames after pre-skip
//! 20  extension (32 B): pre_skip u16, frame_samples u16 (960), seek_interval u16 (50),
//!     flags u16 (bit 0: loop entry prepared), packet_count u32, index_count u32,
//!     loop_start u64 (u64::MAX for none), reserved u64
//! 52  seek index: index_count x u32, the byte offset of packet i x seek_interval in the data
//!     packets: packet_count x (u16 length, 1 to 1276, then the packet)
//! ```
//!
//! A seek decodes from 16 packets (320 ms) before its target and discards up to it, which
//! matches linear decoding to well past 60 dB. At a prepared loop start the cook disabled
//! prediction on the packets around the entry, so 2 packets of pre-roll decode bit for bit
//! as linear playback does.

use std::sync::Arc;

#[cfg(all(feature = "opus", not(target_arch = "wasm32")))]
use opus::{Channels, Decoder};

use crate::{bad, CodecError, MediaCodec, HEADER_BYTES, MAGIC};

/// The rate Opus media is stored and decoded at.
pub const OPUS_RATE: u32 = 48_000;
/// Samples per channel in one packet: 20 ms at 48 kHz.
pub const FRAME_SAMPLES: usize = 960;
/// Packets per seek-index entry: one second.
pub const SEEK_INTERVAL: u16 = 50;
/// Packets decoded before a seek target (320 ms).
pub const SEEK_PREROLL_PACKETS: u64 = 16;
/// Packets decoded before a prepared loop entry.
pub const LOOP_ENTRY_PREROLL_PACKETS: u64 = 2;
/// The longest packet the container allows.
pub const MAX_PACKET_BYTES: usize = 1276;
pub const OPUS_EXTENSION_BYTES: usize = 32;
/// Extension flag: the loop entry was prepared in the cook.
pub(crate) const FLAG_LOOP_ENTRY: u16 = 1;

/// Opus media's layout, checked whole by [`OpusInfo::parse`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OpusInfo {
    pub channels: usize,
    /// Output frames, after pre-skip.
    pub frames: u64,
    /// Samples decoded and discarded at the start of packet 0.
    pub pre_skip: u16,
    pub seek_interval: u16,
    pub loop_entry_prepared: bool,
    pub packet_count: u32,
    pub index_count: u32,
    /// The first frame of the loop body; the loop ends at `frames`.
    pub loop_start: Option<u64>,
    index_at: usize,
    data_at: usize,
}

pub(crate) fn u16_at(bytes: &[u8], at: usize) -> u16 {
    u16::from_le_bytes([bytes[at], bytes[at + 1]])
}

fn u32_at(bytes: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(bytes[at..at + 4].try_into().expect("4 bytes"))
}

fn u64_at(bytes: &[u8], at: usize) -> u64 {
    u64::from_le_bytes(bytes[at..at + 8].try_into().expect("8 bytes"))
}

impl OpusInfo {
    /// Checks Opus media: the header and extension, the seek index, and one walk over every
    /// packet length. Nothing is allocated, and libopus sees nothing.
    pub fn parse(bytes: &[u8]) -> Result<Self, CodecError> {
        let ext = HEADER_BYTES;
        let index_at = ext + OPUS_EXTENSION_BYTES;
        if bytes.len() < index_at || bytes[..4] != MAGIC {
            return Err(bad("Opus media is cut short"));
        }
        if bytes[4] != MediaCodec::Opus.id() {
            return Err(bad("not Opus media"));
        }
        let channels = usize::from(bytes[5]);
        if !(1..=2).contains(&channels) {
            return Err(bad("Opus media must have 1 or 2 channels"));
        }
        if u32_at(bytes, 8) != OPUS_RATE {
            return Err(bad("Opus media must be 48 kHz"));
        }
        let frames = u64_at(bytes, 12);
        let pre_skip = u16_at(bytes, ext);
        let frame_samples = u16_at(bytes, ext + 2);
        let seek_interval = u16_at(bytes, ext + 4);
        let flags = u16_at(bytes, ext + 6);
        let packet_count = u32_at(bytes, ext + 8);
        let index_count = u32_at(bytes, ext + 12);
        let loop_start = u64_at(bytes, ext + 16);
        let reserved = u64_at(bytes, ext + 24);
        if pre_skip == 0 || usize::from(frame_samples) != FRAME_SAMPLES || seek_interval == 0 {
            return Err(bad("bad Opus framing"));
        }
        if flags & !FLAG_LOOP_ENTRY != 0 || reserved != 0 {
            return Err(bad("unknown Opus flags"));
        }
        let packets = frames
            .checked_add(u64::from(pre_skip))
            .map(|n| n.div_ceil(FRAME_SAMPLES as u64))
            .ok_or_else(|| bad("frame count overflows"))?;
        if packets != u64::from(packet_count) {
            return Err(bad("the packet count does not match the frame count"));
        }
        if u64::from(index_count) != u64::from(packet_count).div_ceil(u64::from(seek_interval)) {
            return Err(bad("the seek index has the wrong length"));
        }
        let loop_start = (loop_start != u64::MAX).then_some(loop_start);
        if loop_start.is_some_and(|l| l >= frames) {
            return Err(bad("the loop starts past the end"));
        }
        let loop_entry_prepared = flags & FLAG_LOOP_ENTRY != 0;
        if loop_entry_prepared && loop_start.is_none() {
            return Err(bad("a prepared loop entry with no loop"));
        }
        let data_at = (index_at as u64)
            .checked_add(u64::from(index_count) * 4)
            .filter(|end| *end <= bytes.len() as u64)
            .ok_or_else(|| bad("the seek index runs past the end"))? as usize;
        let mut previous = None;
        for k in 0..index_count as usize {
            let offset = u32_at(bytes, index_at + k * 4);
            let ok = match previous {
                None => offset == 0,
                Some(p) => offset > p,
            };
            if !ok {
                return Err(bad("the seek index does not increase from 0"));
            }
            previous = Some(offset);
        }
        // One walk over the packets: every length in range, every index entry on a packet,
        // and the last packet ending the media.
        let mut at = data_at;
        for packet in 0..packet_count as usize {
            if packet % usize::from(seek_interval) == 0 {
                let entry = u32_at(bytes, index_at + packet / usize::from(seek_interval) * 4);
                if entry as usize != at - data_at {
                    return Err(bad("a seek index entry is not on its packet"));
                }
            }
            let len = bytes
                .get(at..at + 2)
                .map(|b| usize::from(u16::from_le_bytes([b[0], b[1]])))
                .ok_or_else(|| bad("Opus media is cut short"))?;
            if !(1..=MAX_PACKET_BYTES).contains(&len) {
                return Err(bad("an Opus packet has a bad length"));
            }
            at += 2 + len;
            if at > bytes.len() {
                return Err(bad("Opus media is cut short"));
            }
        }
        if at != bytes.len() {
            return Err(bad("Opus media has bytes after its last packet"));
        }
        Ok(Self {
            channels,
            frames,
            pre_skip,
            seek_interval,
            loop_entry_prepared,
            packet_count,
            index_count,
            loop_start,
            index_at,
            data_at,
        })
    }

    /// The byte offset of packet `packet`'s length prefix.
    pub(crate) fn packet_at(&self, bytes: &[u8], packet: u64) -> usize {
        let interval = u64::from(self.seek_interval);
        let entry = (packet / interval) as usize;
        let mut at = self.data_at + u32_at(bytes, self.index_at + entry * 4) as usize;
        for _ in 0..packet % interval {
            at += 2 + usize::from(u16_at(bytes, at));
        }
        at
    }
}

/// Decodes Opus media to interleaved f32 at 48 kHz, seeking to the sample. One per stream; it
/// allocates its decoder and a 20 ms buffer when it opens, and nothing as it decodes.
#[cfg(all(feature = "opus", not(target_arch = "wasm32")))]
pub struct OpusStream {
    bytes: Arc<[u8]>,
    info: OpusInfo,
    decoder: Decoder,
    pcm: Vec<f32>,
    /// Frames of `pcm` still to hand out, from `read`.
    buffered: usize,
    read: usize,
    /// The next packet and the byte offset of its length prefix.
    packet: u64,
    packet_at: usize,
    /// Decoded frames still to drop before output starts (pre-skip and seek pre-roll).
    discard: u64,
    /// The next output frame.
    at: u64,
}

#[cfg(all(feature = "opus", not(target_arch = "wasm32")))]
impl std::fmt::Debug for OpusStream {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OpusStream")
            .field("info", &self.info)
            .field("at", &self.at)
            .finish_non_exhaustive()
    }
}

#[cfg(all(feature = "opus", not(target_arch = "wasm32")))]
fn opus_error(err: opus::Error) -> CodecError {
    bad(format!("Opus: {}", err.description()))
}

#[cfg(all(feature = "opus", not(target_arch = "wasm32")))]
impl OpusStream {
    pub fn open(bytes: Arc<[u8]>) -> Result<Self, CodecError> {
        let info = OpusInfo::parse(&bytes)?;
        let channels = if info.channels == 2 {
            Channels::Stereo
        } else {
            Channels::Mono
        };
        let mut decoder = Decoder::new(OPUS_RATE, channels).map_err(opus_error)?;
        // Downmixes (`snd.mono`, 3D emitters) must not cancel phase-inverted stereo.
        decoder
            .set_phase_inversion_disabled(true)
            .map_err(opus_error)?;
        let mut stream = Self {
            pcm: vec![0.0; FRAME_SAMPLES * info.channels],
            bytes,
            info,
            decoder,
            buffered: 0,
            read: 0,
            packet: 0,
            packet_at: 0,
            discard: 0,
            at: 0,
        };
        stream.seek(0)?;
        Ok(stream)
    }

    pub fn info(&self) -> OpusInfo {
        self.info
    }

    /// libopus decodes as it is asked, so [`OpusStream::decode`] returning no frames is always
    /// the end ([`crate::AsyncOpus::waiting`] is the browser's counterpart).
    pub fn waiting(&self) -> bool {
        false
    }

    /// Nothing to keep ahead: libopus decodes as it is asked ([`crate::AsyncOpus::set_lead`]).
    pub fn set_lead(&mut self, _frames: usize) -> Result<(), CodecError> {
        Ok(())
    }

    /// The next decode starts at `frame`, to the sample.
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
        self.decoder.reset_state().map_err(opus_error)?;
        self.packet = start;
        self.packet_at = if start < u64::from(self.info.packet_count) {
            self.info.packet_at(&self.bytes, start)
        } else {
            self.bytes.len()
        };
        self.discard = frame + skip - start * FRAME_SAMPLES as u64;
        self.buffered = 0;
        self.read = 0;
        self.at = frame;
        Ok(())
    }

    /// Fills `out` with interleaved samples, whole frames only, and returns the frames written.
    /// `Ok(0)` is the end of the media.
    pub fn decode(&mut self, out: &mut [f32]) -> Result<usize, CodecError> {
        let channels = self.info.channels;
        // `Ok(0)` means the end of the media; a buffer that cannot hold one frame is refused,
        // so it never reads as the end (APIPE-34, item 9).
        if out.len() < channels && self.at < self.info.frames {
            return Err(bad("the buffer holds less than one frame"));
        }
        let want = ((out.len() / channels) as u64).min(self.info.frames - self.at) as usize;
        let mut done = 0;
        while done < want {
            if self.buffered == 0 {
                self.decode_packet()?;
                let dropped = self.discard.min(FRAME_SAMPLES as u64) as usize;
                self.discard -= dropped as u64;
                self.read = dropped;
                self.buffered = FRAME_SAMPLES - dropped;
                continue;
            }
            let n = self.buffered.min(want - done);
            out[done * channels..(done + n) * channels]
                .copy_from_slice(&self.pcm[self.read * channels..(self.read + n) * channels]);
            self.read += n;
            self.buffered -= n;
            done += n;
            self.at += n as u64;
        }
        Ok(done)
    }

    fn decode_packet(&mut self) -> Result<(), CodecError> {
        if self.packet >= u64::from(self.info.packet_count) {
            return Err(bad("Opus media ran out of packets"));
        }
        let at = self.packet_at;
        let len = usize::from(u16_at(&self.bytes, at));
        let packet = &self.bytes[at + 2..at + 2 + len];
        // The packet's own table of contents must say one 20 ms frame in the header's channels.
        let samples = opus::packet::get_nb_samples(packet, OPUS_RATE).map_err(opus_error)?;
        let stereo = matches!(
            opus::packet::get_nb_channels(packet).map_err(opus_error)?,
            Channels::Stereo
        );
        if samples != FRAME_SAMPLES || stereo != (self.info.channels == 2) {
            return Err(bad(
                "an Opus packet is not one 20 ms frame in the media's channels",
            ));
        }
        let decoded = self
            .decoder
            .decode_float(packet, &mut self.pcm, false)
            .map_err(opus_error)?;
        if decoded != FRAME_SAMPLES {
            return Err(bad("an Opus packet decoded to the wrong length"));
        }
        self.packet += 1;
        self.packet_at = at + 2 + len;
        Ok(())
    }
}

/// Opus media in a browser build: decoded by WebCodecs, its frames arriving on later turns of
/// the page's event loop (AUD-20).
#[cfg(all(feature = "opus", target_arch = "wasm32"))]
pub type OpusStream = crate::AsyncOpus<crate::WebCodecs>;

#[cfg(all(feature = "opus", target_arch = "wasm32"))]
impl crate::AsyncOpus<crate::WebCodecs> {
    /// Opus media over the page's WebCodecs decoder, refused with [`crate::NO_WEBCODECS`] in
    /// a browser without one.
    pub fn open(bytes: Arc<[u8]>) -> Result<Self, CodecError> {
        let info = OpusInfo::parse(&bytes)?;
        Self::with_decoder(bytes, crate::WebCodecs::new(info.channels)?)
    }
}

/// Opus media in a build without the `opus` feature: [`OpusStream::open`] checks the media and
/// then refuses it with [`crate::NO_OPUS`], so no stream is ever made.
#[cfg(not(feature = "opus"))]
#[derive(Debug)]
pub struct OpusStream {
    never: std::convert::Infallible,
}

#[cfg(not(feature = "opus"))]
impl OpusStream {
    pub fn open(bytes: Arc<[u8]>) -> Result<Self, CodecError> {
        OpusInfo::parse(&bytes)?;
        Err(bad(crate::NO_OPUS))
    }

    pub fn info(&self) -> OpusInfo {
        match self.never {}
    }

    pub fn waiting(&self) -> bool {
        match self.never {}
    }

    pub fn set_lead(&mut self, _frames: usize) -> Result<(), CodecError> {
        match self.never {}
    }

    pub fn seek(&mut self, _frame: u64) -> Result<(), CodecError> {
        match self.never {}
    }

    pub fn decode(&mut self, _out: &mut [f32]) -> Result<usize, CodecError> {
        match self.never {}
    }
}
