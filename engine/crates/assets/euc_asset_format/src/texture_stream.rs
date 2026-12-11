//! A cooked texture split into package levels that stream by distance (IO-06).
//!
//! A package level 0 is the coarsest. For a texture with mips larger than the cook's tail
//! size, level 0 is the **mip tail**: an ordinary `MTEX` record ([`CookedTexture`]) holding
//! every mip whose larger side is at most the tail size, so it reads and draws on its own.
//! Each finer level is an `MTXL` record ([`TextureMipLevel`]) holding one larger mip, the next
//! coarser first: level 1 is the mip just above the tail and the last level is mip 0. A
//! texture that fits the tail is one level, the same `MTEX` bytes as before.
//!
//! Any run of levels from 0 assembles into a [`CookedTexture`] whose top mip is the finest
//! level in the run ([`CookedTexture::from_stream_levels`]), so a renderer uploads a partly
//! resident texture as it uploads a whole one.

use crate::texture::CookedTexture;
use crate::wire::{Reader, Writer};
use crate::FormatError;

pub(crate) const MTXL_MAGIC: &[u8; 4] = b"MTXL";
pub(crate) const MTXL_VERSION: u16 = 1;

/// The mip tail size the cook uses by default (`cook.stream_tail_px`): mips whose larger
/// side is at most 128 pixels stay together in level 0.
pub const DEFAULT_STREAM_TAIL_PX: u32 = 128;

/// One mip of a streamed texture above its tail: package level 1 or finer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TextureMipLevel {
    /// The mip's index in the whole chain: 0 is the full-size image.
    pub mip: u8,
    pub width: u32,
    pub height: u32,
    pub bytes: Vec<u8>,
}

impl TextureMipLevel {
    pub fn encode(&self) -> Vec<u8> {
        let mut w = Writer::with_magic(MTXL_MAGIC, MTXL_VERSION);
        w.u8(self.mip);
        w.u32(self.width);
        w.u32(self.height);
        w.blob(&self.bytes);
        w.finish()
    }

    pub fn decode(bytes: &[u8]) -> Result<Self, FormatError> {
        let (mut r, _) = Reader::with_magic(bytes, MTXL_MAGIC, MTXL_VERSION, "texture mip level")?;
        let mip = r.u8()?;
        let width = r.u32()?;
        let height = r.u32()?;
        if width == 0 || height == 0 {
            return Err(r.err("bad size"));
        }
        if u64::from(width) * u64::from(height) > crate::MAX_TEXTURE_PIXELS {
            return Err(r.err("larger than the cook's limit of 16384 x 16384 pixels"));
        }
        let bytes = r.blob()?;
        r.end()?;
        Ok(Self {
            mip,
            width,
            height,
            bytes,
        })
    }
}

/// True when `bytes` is a texture level above the tail (`MTXL`), not a whole texture.
pub fn is_texture_mip_level(bytes: &[u8]) -> bool {
    bytes.starts_with(MTXL_MAGIC)
}

/// The first mip of `texture`'s tail: the largest mip whose larger side is at most `tail_px`,
/// or the last mip when none is that small. 0 when the whole texture is the tail (one level),
/// as it is for `tail_px` 0, which turns splitting off.
pub fn stream_tail_mip(texture: &CookedTexture, tail_px: u32) -> usize {
    if tail_px == 0 || texture.mips.len() <= 1 {
        return 0;
    }
    (0..texture.mips.len())
        .find(|level| {
            let (w, h) = texture.level_size(*level);
            w.max(h) <= tail_px
        })
        .unwrap_or(texture.mips.len() - 1)
}

/// `texture` as package levels, coarsest first: its mip tail as an `MTEX` record, then one
/// `MTXL` record per larger mip. A texture that fits `tail_px` is one level, its own
/// [`CookedTexture::encode`] bytes.
pub fn split_texture_levels(texture: &CookedTexture, tail_px: u32) -> Vec<Vec<u8>> {
    let tail = stream_tail_mip(texture, tail_px);
    if tail == 0 {
        return vec![texture.encode()];
    }
    let (width, height) = texture.level_size(tail);
    let mut levels = vec![CookedTexture {
        name: texture.name.clone(),
        format: texture.format,
        usage: texture.usage,
        width,
        height,
        mips: texture.mips[tail..].to_vec(),
    }
    .encode()];
    for mip in (0..tail).rev() {
        let (width, height) = texture.level_size(mip);
        levels.push(
            TextureMipLevel {
                mip: mip as u8,
                width,
                height,
                bytes: texture.mips[mip].clone(),
            }
            .encode(),
        );
    }
    levels
}

impl CookedTexture {
    /// The texture made of package levels `0..levels.len()` of a streamed texture: the mip
    /// tail (level 0) and every finer level loaded so far, in order. Its top mip is the finest
    /// level given. Each finer level must be the mip just above the one before it, twice its
    /// size (rounded down, at least 1) and the size its format gives.
    pub fn from_stream_levels<B: AsRef<[u8]>>(levels: &[B]) -> Result<Self, FormatError> {
        let Some(first) = levels.first() else {
            return Err(FormatError::Format(
                "streamed texture: no levels; level 0 is the mip tail".into(),
            ));
        };
        let mut out = CookedTexture::decode(first.as_ref())?;
        if levels.len() == 1 {
            return Ok(out);
        }
        let mut above: Vec<Vec<u8>> = Vec::with_capacity(levels.len() - 1);
        let mut next_mip: Option<u8> = None;
        for (index, bytes) in levels.iter().enumerate().skip(1) {
            let level = TextureMipLevel::decode(bytes.as_ref())?;
            let bad =
                |why: &str| FormatError::Format(format!("streamed texture: level {index} {why}"));
            // The first level above the tail sets the chain; each after it is one mip finer.
            if index > 1 {
                match next_mip {
                    Some(expected) if level.mip == expected => {}
                    Some(expected) => {
                        return Err(bad(&format!("is mip {}, not mip {expected}", level.mip)))
                    }
                    None => return Err(bad("follows mip 0")),
                }
            }
            let (w, h) = (out.width, out.height);
            if ((level.width >> 1).max(1), (level.height >> 1).max(1)) != (w, h)
                || level.width < w
                || level.height < h
            {
                return Err(bad(&format!(
                    "is {}x{}, not twice the {w}x{h} below it",
                    level.width, level.height
                )));
            }
            if Some(level.bytes.len()) != out.format.level_bytes(level.width, level.height) {
                return Err(bad("has a mip size that does not match its format"));
            }
            next_mip = level.mip.checked_sub(1);
            out.width = level.width;
            out.height = level.height;
            above.push(level.bytes);
        }
        if out.mips.len() + above.len() > 32 {
            return Err(FormatError::Format(
                "streamed texture: more than 32 mips".into(),
            ));
        }
        above.reverse();
        above.append(&mut out.mips);
        out.mips = above;
        Ok(out)
    }
}

/// The larger side, in pixels, of each package level of a streamed texture with `levels`
/// levels whose tail's top mip has larger side `tail_px`: each level above the tail doubles
/// it. For a streamer's detail per level (`euc_io::streaming`).
pub fn stream_level_sides(tail_px: u32, levels: usize) -> Vec<u32> {
    (0..levels)
        .map(|level| tail_px.saturating_mul(1u32.checked_shl(level as u32).unwrap_or(u32::MAX)))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{TextureFormat, TextureUsage};

    fn chain(format: TextureFormat, width: u32, height: u32) -> CookedTexture {
        let mut texture = CookedTexture {
            name: "chain".into(),
            format,
            usage: TextureUsage::Color,
            width,
            height,
            mips: Vec::new(),
        };
        let mut level = 0;
        loop {
            let (w, h) = texture.level_size(level);
            let len = format.level_bytes(w, h).unwrap();
            texture
                .mips
                .push((0..len).map(|i| (i * 7 + level * 13) as u8).collect());
            if w == 1 && h == 1 {
                break;
            }
            level += 1;
        }
        texture
    }

    #[test]
    fn a_split_texture_assembles_at_every_level() {
        for (format, w, h) in [
            (TextureFormat::Bc7Srgb, 1024, 256),
            (TextureFormat::Rgba8, 512, 512),
            (TextureFormat::Rgba16F, 300, 17),
            (TextureFormat::Bc5, 4096, 16),
        ] {
            let texture = chain(format, w, h);
            let levels = split_texture_levels(&texture, 128);
            let tail = stream_tail_mip(&texture, 128);
            assert_eq!(levels.len(), tail + 1, "{format:?} {w}x{h}");
            assert!(!is_texture_mip_level(&levels[0]));
            assert!(levels[1..].iter().all(|l| is_texture_mip_level(l)));
            // Level 0 is a texture of its own.
            let coarse = CookedTexture::decode(&levels[0]).unwrap();
            assert!(coarse.width.max(coarse.height) <= 128);
            assert_eq!(coarse.mips, texture.mips[tail..]);
            // Every prefix is the chain from that mip down.
            for upto in 1..=levels.len() {
                let partial = CookedTexture::from_stream_levels(&levels[..upto]).unwrap();
                let top = tail + 1 - upto;
                assert_eq!(
                    (partial.width, partial.height),
                    texture.level_size(top),
                    "{format:?} {w}x{h} upto {upto}"
                );
                assert_eq!(partial.mips, texture.mips[top..]);
            }
            assert_eq!(CookedTexture::from_stream_levels(&levels).unwrap(), texture);
            let sides = stream_level_sides(coarse.width.max(coarse.height), levels.len());
            assert_eq!(*sides.last().unwrap(), w.max(h));
        }
    }

    #[test]
    fn a_texture_inside_the_tail_is_one_level_of_its_own_bytes() {
        let texture = chain(TextureFormat::Bc7, 128, 64);
        assert_eq!(split_texture_levels(&texture, 128), [texture.encode()]);
        let big = chain(TextureFormat::Bc7, 1024, 1024);
        assert_eq!(split_texture_levels(&big, 0), [big.encode()]);
        let mut one = big.clone();
        one.mips.truncate(1);
        assert_eq!(split_texture_levels(&one, 128), [one.encode()]);
        // A chain cut short of the tail keeps its last mip as the tail.
        let mut short = big.clone();
        short.mips.truncate(3);
        let levels = split_texture_levels(&short, 128);
        assert_eq!(levels.len(), 3);
        assert_eq!(CookedTexture::from_stream_levels(&levels).unwrap(), short);
    }

    #[test]
    fn broken_level_runs_are_refused() {
        let texture = chain(TextureFormat::Rgba8, 1024, 512);
        let levels = split_texture_levels(&texture, 128);
        let none: [Vec<u8>; 0] = [];
        assert!(CookedTexture::from_stream_levels(&none).is_err());
        // A gap: level 2 without level 1.
        let gap = [levels[0].clone(), levels[2].clone()];
        let err = CookedTexture::from_stream_levels(&gap).unwrap_err();
        assert!(err.to_string().contains("not twice"), "{err}");
        // Two levels out of order.
        let swapped = [levels[0].clone(), levels[2].clone(), levels[1].clone()];
        assert!(CookedTexture::from_stream_levels(&swapped).is_err());
        // A level whose bytes do not match its size.
        let mut level = TextureMipLevel::decode(&levels[1]).unwrap();
        level.bytes.pop();
        let short = [levels[0].clone(), level.encode()];
        let err = CookedTexture::from_stream_levels(&short).unwrap_err();
        assert!(err.to_string().contains("does not match"), "{err}");
        // A level from another chain: right size, wrong mip index.
        let mut level = TextureMipLevel::decode(&levels[1]).unwrap();
        level.mip += 1;
        let wrong = [levels[0].clone(), level.encode(), levels[2].clone()];
        assert!(CookedTexture::from_stream_levels(&wrong).is_err());
        // An MTXL where the tail should be, and a hostile size.
        assert!(CookedTexture::from_stream_levels(&levels[1..]).is_err());
        let huge = TextureMipLevel {
            mip: 0,
            width: u32::MAX,
            height: u32::MAX,
            bytes: Vec::new(),
        };
        assert!(TextureMipLevel::decode(&huge.encode()).is_err());
    }
}
