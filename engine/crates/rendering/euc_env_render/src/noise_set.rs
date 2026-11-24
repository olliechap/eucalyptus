//! The cooked cloud noise set (ENV-21): the clouds' three noises as the GPU stores them, in a
//! versioned format the module's cook crate (`euc_env_render_cook`) writes and the feature
//! uploads in place of its GPU bake ([`crate::EnvironmentHandle::set_cloud_noise`]).
//!
//! The procedural set is the CPU noise of [`crate::clouds`] (`shape_noise`, `detail_noise`,
//! `cover_noise`), which the CPU twin reads, rounded as the GPU stores it: 8-bit unorm for the
//! shape and detail noise, the rank for the equalised coverage noise. A game may write a set of
//! its own with [`CloudNoiseSet::new`] and [`CloudNoiseSet::encode`].
//!
//! The format, little-endian:
//!
//! ```text
//! magic "MCNS" | version u16 | reserved u16 (0)
//! shape:  size u16 (128) | channels u8 (>= 2) | sample bytes u8 (1) | size³ · channels bytes
//! detail: size u16 (32)  | channels u8 (>= 1) | sample bytes u8 (1) | size³ · channels bytes
//! cover:  size u16 (256) | channels u8 (>= 1) | sample bytes u8 (2) | size² · channels u16
//! ```
//!
//! Texels run x fastest, then y, then z (the coverage noise: x, then z), channels interleaved.
//! An 8-bit sample `b` reads as `b / 255`; a coverage sample `v` as `(v + ½) / 65536`. Channels
//! past the ones the clouds read are accepted and dropped.

use crate::clouds::{
    cover_ranks, detail_noise, shape_noise, COVER_NOISE_SIZE, DETAIL_NOISE_SIZE, SHAPE_NOISE_SIZE,
};

/// The first four bytes of an encoded set.
pub const CLOUD_NOISE_MAGIC: [u8; 4] = *b"MCNS";
/// The format's version.
pub const CLOUD_NOISE_VERSION: u16 = 1;
/// The procedural noise's version: bumped whenever its texels change, so a cook keyed on it
/// makes the set again.
pub const CLOUD_NOISE_GENERATOR_VERSION: u32 = 1;

/// One of a set's three noises.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CloudNoiseVolume {
    /// The shape noise, 128³: Perlin-Worley (r) and a Worley fbm an octave up (g).
    Shape,
    /// The detail noise, 32³: a Worley fbm.
    Detail,
    /// The equalised coverage noise, 256².
    Cover,
}

impl CloudNoiseVolume {
    /// Texels a side the clouds read.
    pub fn size(self) -> u32 {
        match self {
            CloudNoiseVolume::Shape => SHAPE_NOISE_SIZE,
            CloudNoiseVolume::Detail => DETAIL_NOISE_SIZE,
            CloudNoiseVolume::Cover => COVER_NOISE_SIZE,
        }
    }

    /// Channels the clouds read.
    pub fn channels(self) -> u8 {
        match self {
            CloudNoiseVolume::Shape => 2,
            CloudNoiseVolume::Detail | CloudNoiseVolume::Cover => 1,
        }
    }

    /// Bytes a sample.
    fn sample_bytes(self) -> u8 {
        match self {
            CloudNoiseVolume::Cover => 2,
            _ => 1,
        }
    }

    /// Texels in the volume: a cube, or a square for the coverage noise.
    pub fn texels(self) -> usize {
        let n = self.size() as usize;
        match self {
            CloudNoiseVolume::Cover => n * n,
            _ => n * n * n,
        }
    }
}

/// Why bytes or texels are not a cloud noise set.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum CloudNoiseError {
    #[error("cloud noise set ends early")]
    Truncated,
    #[error("not a cloud noise set (no MCNS magic)")]
    NotASet,
    #[error("cloud noise set version {0} is not {CLOUD_NOISE_VERSION}")]
    Version(u16),
    #[error("cloud noise {volume:?} is {size} texels a side; the clouds read {need}")]
    Size {
        volume: CloudNoiseVolume,
        size: u32,
        need: u32,
    },
    /// The module spec's `InvalidCloudNoise`: a volume holds fewer channels than the clouds
    /// read, or samples of the wrong width.
    #[error("cloud noise {volume:?} has {have} channels of the required {need}")]
    MissingChannels {
        volume: CloudNoiseVolume,
        have: u8,
        need: u8,
    },
    #[error("cloud noise {volume:?} samples are {have} bytes, not {need}")]
    SampleWidth {
        volume: CloudNoiseVolume,
        have: u8,
        need: u8,
    },
    #[error("cloud noise {volume:?} holds {len} texels, not {need}")]
    Length {
        volume: CloudNoiseVolume,
        len: usize,
        need: usize,
    },
    #[error("trailing bytes after a cloud noise set")]
    TrailingBytes,
}

/// The clouds' three noises as the GPU samples them.
#[derive(Clone, PartialEq, Eq)]
pub struct CloudNoiseSet {
    shape: Vec<[u8; 2]>,
    detail: Vec<u8>,
    cover: Vec<u16>,
}

impl std::fmt::Debug for CloudNoiseSet {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CloudNoiseSet")
            .field("shape", &self.shape.len())
            .field("detail", &self.detail.len())
            .field("cover", &self.cover.len())
            .finish()
    }
}

/// What an 8-bit unorm texel stores for `v`: the byte whose `b / 255` is
/// [`crate::clouds::unorm8`]'s value.
fn unorm8_byte(v: f32) -> u8 {
    (v.clamp(0.0, 1.0) * 255.0).round() as u8
}

fn texel_u(i: u32, n: u32) -> f32 {
    (i as f32 + 0.5) / n as f32
}

impl CloudNoiseSet {
    /// A set from its texels: `shape` 128³ pairs, `detail` 32³ and `cover` 256², in the
    /// format's order.
    pub fn new(
        shape: Vec<[u8; 2]>,
        detail: Vec<u8>,
        cover: Vec<u16>,
    ) -> Result<Self, CloudNoiseError> {
        for (volume, len) in [
            (CloudNoiseVolume::Shape, shape.len()),
            (CloudNoiseVolume::Detail, detail.len()),
            (CloudNoiseVolume::Cover, cover.len()),
        ] {
            if len != volume.texels() {
                return Err(CloudNoiseError::Length {
                    volume,
                    len,
                    need: volume.texels(),
                });
            }
        }
        Ok(Self {
            shape,
            detail,
            cover,
        })
    }

    /// The shape noise's slice `z` (128² pairs, x fastest), as the procedural noise gives it.
    pub fn procedural_shape_slice(z: u32) -> Vec<[u8; 2]> {
        let n = SHAPE_NOISE_SIZE;
        let mut out = Vec::with_capacity((n * n) as usize);
        for y in 0..n {
            for x in 0..n {
                let u = [texel_u(x, n), texel_u(y, n), texel_u(z, n)];
                out.push(shape_noise(u).map(unorm8_byte));
            }
        }
        out
    }

    /// The detail noise's slice `z` (32², x fastest), as the procedural noise gives it.
    pub fn procedural_detail_slice(z: u32) -> Vec<u8> {
        let n = DETAIL_NOISE_SIZE;
        let mut out = Vec::with_capacity((n * n) as usize);
        for y in 0..n {
            for x in 0..n {
                let u = [texel_u(x, n), texel_u(y, n), texel_u(z, n)];
                out.push(unorm8_byte(detail_noise(u)));
            }
        }
        out
    }

    /// The procedural coverage noise: each texel's rank among all of them.
    pub fn procedural_cover() -> Vec<u16> {
        cover_ranks()
    }

    /// The procedural set, made on one thread. The cook crate makes the same bytes on many.
    pub fn procedural() -> Self {
        let shape = (0..SHAPE_NOISE_SIZE)
            .flat_map(Self::procedural_shape_slice)
            .collect();
        let detail = (0..DETAIL_NOISE_SIZE)
            .flat_map(Self::procedural_detail_slice)
            .collect();
        Self {
            shape,
            detail,
            cover: Self::procedural_cover(),
        }
    }

    /// The shape noise's pairs, x fastest, then y, then z.
    pub fn shape(&self) -> &[[u8; 2]] {
        &self.shape
    }

    /// The detail noise's texels, x fastest, then y, then z.
    pub fn detail(&self) -> &[u8] {
        &self.detail
    }

    /// The coverage noise's samples, x fastest, then z; each reads as `(v + ½) / 65536`.
    pub fn cover(&self) -> &[u16] {
        &self.cover
    }

    /// The coverage noise's values as the clouds read them.
    pub fn cover_values(&self) -> Vec<f32> {
        self.cover.iter().map(|v| cover_value(*v)).collect()
    }

    /// The shape texel `(x, y, z)` as the GPU reads it.
    pub(crate) fn shape_texel(&self, x: u32, y: u32, z: u32) -> [f32; 2] {
        let n = SHAPE_NOISE_SIZE;
        self.shape[((z * n + y) * n + x) as usize].map(|b| f32::from(b) / 255.0)
    }

    /// The detail texel `(x, y, z)` as the GPU reads it.
    pub(crate) fn detail_texel(&self, x: u32, y: u32, z: u32) -> f32 {
        let n = DETAIL_NOISE_SIZE;
        f32::from(self.detail[((z * n + y) * n + x) as usize]) / 255.0
    }

    /// The set in the `MCNS` format.
    pub fn encode(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(
            8 + 12 + self.shape.len() * 2 + self.detail.len() + self.cover.len() * 2,
        );
        out.extend_from_slice(&CLOUD_NOISE_MAGIC);
        out.extend_from_slice(&CLOUD_NOISE_VERSION.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        let header = |out: &mut Vec<u8>, volume: CloudNoiseVolume| {
            out.extend_from_slice(&(volume.size() as u16).to_le_bytes());
            out.push(volume.channels());
            out.push(volume.sample_bytes());
        };
        header(&mut out, CloudNoiseVolume::Shape);
        for pair in &self.shape {
            out.extend_from_slice(pair);
        }
        header(&mut out, CloudNoiseVolume::Detail);
        out.extend_from_slice(&self.detail);
        header(&mut out, CloudNoiseVolume::Cover);
        for v in &self.cover {
            out.extend_from_slice(&v.to_le_bytes());
        }
        out
    }

    /// Reads a set, refusing anything [`Self::encode`] cannot have written but for channels
    /// past the ones the clouds read, which are dropped. Never panics, and allocates no more
    /// than the bytes hold.
    pub fn decode(bytes: &[u8]) -> Result<Self, CloudNoiseError> {
        let mut r = Reader { bytes, at: 0 };
        if r.take(4)? != CLOUD_NOISE_MAGIC {
            return Err(CloudNoiseError::NotASet);
        }
        let version = r.u16()?;
        if version != CLOUD_NOISE_VERSION {
            return Err(CloudNoiseError::Version(version));
        }
        let _reserved = r.u16()?;
        let shape = r.volume(CloudNoiseVolume::Shape, |s| [s[0], s[1]])?;
        let detail = r.volume(CloudNoiseVolume::Detail, |s| s[0])?;
        let cover = r.volume(CloudNoiseVolume::Cover, |s| {
            u16::from_le_bytes([s[0], s[1]])
        })?;
        if r.at != bytes.len() {
            return Err(CloudNoiseError::TrailingBytes);
        }
        Ok(Self {
            shape,
            detail,
            cover,
        })
    }
}

/// A coverage sample's value.
pub(crate) fn cover_value(v: u16) -> f32 {
    (f32::from(v) + 0.5) / 65_536.0
}

struct Reader<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8], CloudNoiseError> {
        let end = self.at.checked_add(n).ok_or(CloudNoiseError::Truncated)?;
        let out = self
            .bytes
            .get(self.at..end)
            .ok_or(CloudNoiseError::Truncated)?;
        self.at = end;
        Ok(out)
    }

    fn u16(&mut self) -> Result<u16, CloudNoiseError> {
        let b = self.take(2)?;
        Ok(u16::from_le_bytes([b[0], b[1]]))
    }

    /// One volume's header and samples; `first` reads the channels the clouds use from one
    /// texel's samples.
    fn volume<T>(
        &mut self,
        volume: CloudNoiseVolume,
        first: impl Fn(&[u8]) -> T,
    ) -> Result<Vec<T>, CloudNoiseError> {
        let size = u32::from(self.u16()?);
        let head = self.take(2)?;
        let (channels, width) = (head[0], head[1]);
        if size != volume.size() {
            return Err(CloudNoiseError::Size {
                volume,
                size,
                need: volume.size(),
            });
        }
        if channels < volume.channels() {
            return Err(CloudNoiseError::MissingChannels {
                volume,
                have: channels,
                need: volume.channels(),
            });
        }
        if width != volume.sample_bytes() {
            return Err(CloudNoiseError::SampleWidth {
                volume,
                have: width,
                need: volume.sample_bytes(),
            });
        }
        let stride = usize::from(channels) * usize::from(width);
        let data = self.take(volume.texels() * stride)?;
        Ok(data.chunks_exact(stride).map(first).collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::clouds::{cover_noise, unorm8};

    /// A small set with recognisable texels, for the format tests (the procedural one is slow
    /// in a debug build).
    fn pattern() -> CloudNoiseSet {
        let shape = (0..CloudNoiseVolume::Shape.texels())
            .map(|i| [(i % 251) as u8, (i % 241) as u8])
            .collect();
        let detail = (0..CloudNoiseVolume::Detail.texels())
            .map(|i| (i % 239) as u8)
            .collect();
        let cover = (0..CloudNoiseVolume::Cover.texels())
            .map(|i| (i * 7919 % 65_536) as u16)
            .collect();
        CloudNoiseSet::new(shape, detail, cover).unwrap()
    }

    #[test]
    fn a_set_round_trips() {
        let set = pattern();
        let bytes = set.encode();
        assert_eq!(&bytes[..4], b"MCNS");
        assert_eq!(
            bytes.len(),
            8 + 12 + 128 * 128 * 128 * 2 + 32 * 32 * 32 + 256 * 256 * 2
        );
        assert_eq!(CloudNoiseSet::decode(&bytes).unwrap(), set);
    }

    #[test]
    fn decode_refuses_what_encode_cannot_write() {
        let bytes = pattern().encode();
        let err = |b: &[u8]| CloudNoiseSet::decode(b).unwrap_err();
        assert_eq!(err(&bytes[..3]), CloudNoiseError::Truncated);
        assert_eq!(err(&bytes[..bytes.len() - 1]), CloudNoiseError::Truncated);
        let mut foreign = bytes.clone();
        foreign[0] = b'X';
        assert_eq!(err(&foreign), CloudNoiseError::NotASet);
        let mut newer = bytes.clone();
        newer[4] = 2;
        assert_eq!(err(&newer), CloudNoiseError::Version(2));
        let mut small = bytes.clone();
        small[8..10].copy_from_slice(&64u16.to_le_bytes());
        assert_eq!(
            err(&small),
            CloudNoiseError::Size {
                volume: CloudNoiseVolume::Shape,
                size: 64,
                need: 128
            }
        );
        let mut one = bytes.clone();
        one[10] = 1;
        assert_eq!(
            err(&one),
            CloudNoiseError::MissingChannels {
                volume: CloudNoiseVolume::Shape,
                have: 1,
                need: 2
            }
        );
        let detail_at = 8 + 4 + 128 * 128 * 128 * 2;
        let mut none = bytes.clone();
        none[detail_at + 2] = 0;
        assert_eq!(
            err(&none),
            CloudNoiseError::MissingChannels {
                volume: CloudNoiseVolume::Detail,
                have: 0,
                need: 1
            }
        );
        let cover_at = detail_at + 4 + 32 * 32 * 32;
        let mut narrow = bytes.clone();
        narrow[cover_at + 3] = 1;
        assert_eq!(
            err(&narrow),
            CloudNoiseError::SampleWidth {
                volume: CloudNoiseVolume::Cover,
                have: 1,
                need: 2
            }
        );
        let mut long = bytes.clone();
        long.push(0);
        assert_eq!(err(&long), CloudNoiseError::TrailingBytes);
        assert!(matches!(
            CloudNoiseSet::new(vec![[0; 2]; 3], vec![], vec![]),
            Err(CloudNoiseError::Length {
                volume: CloudNoiseVolume::Shape,
                ..
            })
        ));
    }

    #[test]
    fn extra_channels_are_dropped() {
        let set = pattern();
        // The same set written with four shape channels and three detail channels.
        let mut bytes = Vec::new();
        bytes.extend_from_slice(b"MCNS");
        bytes.extend_from_slice(&1u16.to_le_bytes());
        bytes.extend_from_slice(&0u16.to_le_bytes());
        bytes.extend_from_slice(&128u16.to_le_bytes());
        bytes.extend_from_slice(&[4, 1]);
        for p in set.shape() {
            bytes.extend_from_slice(&[p[0], p[1], 7, 9]);
        }
        bytes.extend_from_slice(&32u16.to_le_bytes());
        bytes.extend_from_slice(&[3, 1]);
        for d in set.detail() {
            bytes.extend_from_slice(&[*d, 1, 2]);
        }
        bytes.extend_from_slice(&256u16.to_le_bytes());
        bytes.extend_from_slice(&[1, 2]);
        for v in set.cover() {
            bytes.extend_from_slice(&v.to_le_bytes());
        }
        assert_eq!(CloudNoiseSet::decode(&bytes).unwrap(), set);
    }

    #[test]
    fn the_procedural_texels_are_the_noise_as_the_gpu_stores_it() {
        // Two slices of each 3D noise and the whole coverage noise.
        for z in [0, 77] {
            let slice = CloudNoiseSet::procedural_shape_slice(z);
            for (i, pair) in slice.iter().enumerate().step_by(97) {
                let (x, y) = (i as u32 % 128, i as u32 / 128);
                let want =
                    shape_noise([texel_u(x, 128), texel_u(y, 128), texel_u(z, 128)]).map(unorm8);
                assert_eq!(pair.map(|b| f32::from(b) / 255.0), want);
            }
        }
        let slice = CloudNoiseSet::procedural_detail_slice(19);
        for (i, d) in slice.iter().enumerate() {
            let (x, y) = (i as u32 % 32, i as u32 / 32);
            let want = unorm8(detail_noise([
                texel_u(x, 32),
                texel_u(y, 32),
                texel_u(19, 32),
            ]));
            assert_eq!(f32::from(*d) / 255.0, want);
        }
        let cover = CloudNoiseSet::procedural_cover();
        let values: Vec<f32> = cover.iter().map(|v| cover_value(*v)).collect();
        assert_eq!(values, cover_noise());
        // An equalised noise is a permutation of the ranks.
        let mut sorted = cover.clone();
        sorted.sort_unstable();
        assert!(sorted.iter().enumerate().all(|(i, v)| *v as usize == i));
    }
}
