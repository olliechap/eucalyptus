//! Block and stream codecs for every module: `.mpak` blocks today, and snapshots, saves and
//! telemetry batches as they come. zstd is libzstd 1.5.7 through the `zstd` crate, at the exact
//! versions pinned in the workspace (IO-05 decision, BSD-3-Clause). This is the only crate that
//! may depend on it, and no zstd type crosses its API.
//!
//! Compression is one-shot, on one thread, with every parameter set, so the same input, level
//! and dictionary give the same bytes on every run and machine with this library version.
//! Parallelism comes from compressing separate blocks on kernel jobs. Decompression is exact:
//! one frame, its content size stated and equal to the output buffer, a window of at most
//! [`MAX_WINDOW_LOG`], and nothing after it.

use zstd::zstd_safe::{self, CCtx, CDict, CParameter, DCtx, DDict, DParameter};

/// The libzstd version this crate is pinned to, as `ZSTD_versionNumber()` gives it.
pub const ZSTD_VERSION: u32 = 10507;

/// The version of the parameters [`compress_zstd`] sets. Bump it when one changes: cooked bytes
/// change with it.
pub const CODEC_PARAMS_VERSION: u32 = 1;

/// The highest compression level offered. Levels 20 to 22 and negative levels are not.
pub const MAX_LEVEL: u8 = 19;

/// The largest window a frame may ask for when it is decoded: 128 KiB, twice the largest
/// `.mpak` block.
pub const MAX_WINDOW_LOG: u32 = 17;

/// The zstd frame magic number.
const ZSTD_MAGIC: [u8; 4] = 0xFD2F_B528u32.to_le_bytes();

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum CompressError {
    #[error("compression level {0} is out of range (1 to 19)")]
    Level(u8),
    #[error("zstd could not compress: {0}")]
    Compress(&'static str),
    #[error("not a zstd frame")]
    NotAFrame,
    #[error("the frame is {frame} bytes but {given} were given")]
    FrameSize { frame: u64, given: u64 },
    #[error("the frame holds {content:?} bytes but the output is {output}")]
    ContentSize { content: Option<u64>, output: u64 },
    #[error("the frame needs a {0} byte window; the limit is 128 KiB")]
    Window(u64),
    #[error("zstd could not decompress: {0}")]
    Decompress(&'static str),
    #[error("a dictionary could not be prepared")]
    Dictionary,
}

/// The libzstd this build linked, as `ZSTD_versionNumber()` gives it.
pub fn zstd_version() -> u32 {
    zstd_safe::version_number()
}

/// What decides the bytes [`compress_zstd`] writes, besides its input, level and dictionary:
/// the libzstd version and [`CODEC_PARAMS_VERSION`]. Build ids hash it.
pub fn fingerprint() -> u64 {
    (u64::from(zstd_version()) << 32) | u64::from(CODEC_PARAMS_VERSION)
}

/// The id a trained zstd dictionary carries in its header, or 0 for a raw-content dictionary.
pub fn dictionary_id(bytes: &[u8]) -> u32 {
    zstd_safe::get_dict_id_from_dict(bytes).map_or(0, |id| id.get())
}

/// A dictionary prepared for compression at one level.
pub struct EncoderDict {
    dict: CDict<'static>,
    level: u8,
}

impl EncoderDict {
    /// Prepares `bytes` (a trained dictionary, or raw content) for compression at `level`.
    pub fn new(bytes: &[u8], level: u8) -> Result<Self, CompressError> {
        check_level(level)?;
        let dict = CDict::try_create(bytes, i32::from(level)).ok_or(CompressError::Dictionary)?;
        Ok(Self { dict, level })
    }
}

impl std::fmt::Debug for EncoderDict {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("EncoderDict")
            .field("level", &self.level)
            .finish()
    }
}

/// A dictionary prepared for decompression, shared read-only across workers.
pub struct DecoderDict {
    dict: DDict<'static>,
}

impl DecoderDict {
    pub fn new(bytes: &[u8]) -> Result<Self, CompressError> {
        let dict = DDict::try_create(bytes).ok_or(CompressError::Dictionary)?;
        Ok(Self { dict })
    }
}

impl std::fmt::Debug for DecoderDict {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DecoderDict").finish_non_exhaustive()
    }
}

fn check_level(level: u8) -> Result<(), CompressError> {
    if (1..=MAX_LEVEL).contains(&level) {
        Ok(())
    } else {
        Err(CompressError::Level(level))
    }
}

/// Compresses `src` into one zstd frame appended to `out`. With a dictionary, the dictionary's
/// level is used and must equal `level`.
pub fn compress_zstd(
    src: &[u8],
    level: u8,
    dict: Option<&EncoderDict>,
    out: &mut Vec<u8>,
) -> Result<(), CompressError> {
    check_level(level)?;
    if dict.is_some_and(|d| d.level != level) {
        return Err(CompressError::Level(level));
    }
    let fail = |code| CompressError::Compress(zstd_safe::get_error_name(code));
    let mut cctx = CCtx::try_create().ok_or(CompressError::Compress("no context"))?;
    for param in [
        CParameter::CompressionLevel(i32::from(level)),
        CParameter::ContentSizeFlag(true),
        CParameter::ChecksumFlag(false),
        CParameter::DictIdFlag(false),
        CParameter::EnableLongDistanceMatching(false),
    ] {
        cctx.set_parameter(param).map_err(fail)?;
    }
    cctx.set_pledged_src_size(Some(src.len() as u64))
        .map_err(fail)?;
    if let Some(dict) = dict {
        cctx.ref_cdict(&dict.dict).map_err(fail)?;
    }
    let start = out.len();
    out.resize(start + zstd_safe::compress_bound(src.len()), 0);
    let written = cctx.compress2(&mut out[start..], src).map_err(fail);
    out.truncate(start + *written.as_ref().unwrap_or(&0));
    written.map(|_| ())
}

/// The content size `src`'s frame header states, so a caller can refuse a frame too large for it
/// before allocating the output. `src` must be exactly one zstd frame, as
/// [`BlockDecoder::decompress_zstd`] requires; a frame that does not state its size is
/// [`CompressError::ContentSize`]. This reads only the header: decoding can still fail.
pub fn zstd_frame_content_size(src: &[u8]) -> Result<u64, CompressError> {
    if src.len() < 4 || src[..4] != ZSTD_MAGIC {
        return Err(CompressError::NotAFrame);
    }
    let frame = zstd_safe::find_frame_compressed_size(src)
        .map_err(|code| CompressError::Decompress(zstd_safe::get_error_name(code)))?;
    if frame != src.len() {
        return Err(CompressError::FrameSize {
            frame: frame as u64,
            given: src.len() as u64,
        });
    }
    match zstd_safe::get_frame_content_size(src) {
        Ok(Some(size)) => Ok(size),
        Ok(None) => Err(CompressError::ContentSize {
            content: None,
            output: 0,
        }),
        Err(_) => Err(CompressError::Decompress("bad frame header")),
    }
}

/// Decompresses zstd blocks, reusing one context. Keep one per worker.
pub struct BlockDecoder {
    dctx: DCtx<'static>,
}

impl std::fmt::Debug for BlockDecoder {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("BlockDecoder").finish_non_exhaustive()
    }
}

impl BlockDecoder {
    pub fn new() -> Result<Self, CompressError> {
        let mut dctx = DCtx::try_create().ok_or(CompressError::Decompress("no context"))?;
        dctx.set_parameter(DParameter::WindowLogMax(MAX_WINDOW_LOG))
            .map_err(|code| CompressError::Decompress(zstd_safe::get_error_name(code)))?;
        Ok(Self { dctx })
    }

    /// Decompresses `src`, exactly one zstd frame, into all of `dst`. The frame's stated
    /// content size must equal `dst.len()`, and it must decode to exactly that many bytes.
    pub fn decompress_zstd(
        &mut self,
        src: &[u8],
        dst: &mut [u8],
        dict: Option<&DecoderDict>,
    ) -> Result<(), CompressError> {
        if src.len() < 4 || src[..4] != ZSTD_MAGIC {
            return Err(CompressError::NotAFrame);
        }
        let frame = zstd_safe::find_frame_compressed_size(src)
            .map_err(|code| CompressError::Decompress(zstd_safe::get_error_name(code)))?;
        if frame != src.len() {
            return Err(CompressError::FrameSize {
                frame: frame as u64,
                given: src.len() as u64,
            });
        }
        let content = zstd_safe::get_frame_content_size(src)
            .map_err(|_| CompressError::Decompress("bad frame header"))?;
        if content != Some(dst.len() as u64) {
            return Err(CompressError::ContentSize {
                content,
                output: dst.len() as u64,
            });
        }
        // This header check is what enforces the window limit: libzstd's one-shot decode into a
        // sized buffer does not apply `WindowLogMax`.
        if let Some(window) = window_size(src).filter(|w| *w > 1 << MAX_WINDOW_LOG) {
            return Err(CompressError::Window(window));
        }
        let fail = |code| CompressError::Decompress(zstd_safe::get_error_name(code));
        let written = match dict {
            Some(dict) => self.dctx.decompress_using_ddict(dst, src, &dict.dict),
            None => self.dctx.decompress(dst, src),
        }
        .map_err(fail)?;
        if written != dst.len() {
            return Err(CompressError::ContentSize {
                content: Some(written as u64),
                output: dst.len() as u64,
            });
        }
        Ok(())
    }
}

/// The window a frame asks for (RFC 8878, 3.1.1.1.2), or `None` for a single-segment frame,
/// which decodes straight into the output and needs no window of its own.
fn window_size(frame: &[u8]) -> Option<u64> {
    let descriptor = *frame.get(4)?;
    if descriptor & 0x20 != 0 {
        return None;
    }
    let window = *frame.get(5)?;
    let base = 1u64 << (10 + u32::from(window >> 3));
    Some(base + base / 8 * u64::from(window & 7))
}

#[cfg(test)]
mod tests;
