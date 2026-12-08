//! Animation compression: clips are resampled at a fixed rate, and each component of each
//! track is range-quantised with the fewest bits that keep it within a tolerance. Constant
//! components take no bits. Decoding is one multiply and one add in f32 per value, so it gives
//! the same bits on every platform. The cooked format is `MANI`.

use crate::codec::{Reader, Wire, Writer};
use crate::ir::{AnimChannelIr, AnimPath, AnimationIr, Interpolation};
use crate::AssetError;

/// The animation processor's version. Bump it on any change to cooked clip bytes. Only scene
/// cooks key on it (APIPE-48). Version 2 resamples rotations with `euc_math`'s strict slerp.
pub const ANIM_PROCESSOR_VERSION: u32 = 2;

const MANI_MAGIC: &[u8; 4] = b"MANI";
const MANI_VERSION: u16 = 1;
/// Raw f32 storage, used when 24 bits cannot meet the tolerance.
const RAW_BITS: u8 = 32;

/// Error tolerances for compression, per component.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AnimSettings {
    /// Frames per second the clip is resampled at.
    pub sample_rate: f32,
    /// Metres.
    pub translation_tolerance: f32,
    /// Quaternion component units (about 2x this in radians).
    pub rotation_tolerance: f32,
    pub scale_tolerance: f32,
    pub weight_tolerance: f32,
}

impl Default for AnimSettings {
    fn default() -> Self {
        Self {
            sample_rate: 30.0,
            translation_tolerance: 1e-4,
            rotation_tolerance: 1e-4,
            scale_tolerance: 1e-4,
            weight_tolerance: 1e-3,
        }
    }
}

impl AnimSettings {
    pub fn tolerance(&self, path: AnimPath) -> f32 {
        match path {
            AnimPath::Translation => self.translation_tolerance,
            AnimPath::Rotation => self.rotation_tolerance,
            AnimPath::Scale => self.scale_tolerance,
            AnimPath::Weights => self.weight_tolerance,
        }
    }
}

/// One quantised component over every frame.
#[derive(Clone, Debug, PartialEq)]
pub struct QuantChannel {
    pub min: f32,
    pub step: f32,
    /// 0 for a constant, 1 to 24 for quantised values, 32 for raw f32.
    pub bits: u8,
    pub data: Vec<u8>,
}

impl QuantChannel {
    fn value(&self, frame: usize) -> f32 {
        match self.bits {
            0 => self.min,
            RAW_BITS => {
                let at = frame * 4;
                f32::from_le_bytes(self.data[at..at + 4].try_into().expect("4"))
            }
            bits => {
                self.min + read_bits(&self.data, frame * bits as usize, bits) as f32 * self.step
            }
        }
    }
}

/// A node's animated property.
#[derive(Clone, Debug, PartialEq)]
pub struct Track {
    /// Scene node index.
    pub node: u32,
    pub path: AnimPath,
    pub channels: Vec<QuantChannel>,
}

/// A compressed clip.
#[derive(Clone, Debug, PartialEq)]
pub struct CompressedClip {
    pub name: String,
    pub duration: f32,
    pub sample_rate: f32,
    pub frame_count: u32,
    pub tracks: Vec<Track>,
}

/// The highest clip sample rate, in frames a second.
pub const MAX_CLIP_SAMPLE_RATE: f32 = 1000.0;
/// The longest clip, in seconds.
pub const MAX_CLIP_SECONDS: f32 = 3600.0;
/// The most values (key times plus components, over every track) a clip expands to in
/// [`CompressedClip::to_ir`]: 64 Mi, 256 MiB of `f32`. The cook refuses a clip over it and
/// [`CompressedClip::decode`] refuses a header that asks for more before it allocates, so a
/// crafted clip cannot ask for gigabytes from a few bytes (APIPE-29).
pub const MAX_CLIP_IR_VALUES: u64 = 1 << 26;

/// The frame count the cook writes for a clip of `duration` seconds at `sample_rate`.
fn clip_frame_count(duration: f32, sample_rate: f32) -> u32 {
    (duration * sample_rate).ceil() as u32 + 1
}

/// The values `to_ir` makes for one track of `components` channels over `frame_count` frames:
/// one time and `components` values a frame.
fn track_ir_values(frame_count: u32, components: usize) -> u64 {
    u64::from(frame_count) * (1 + components as u64)
}

/// Resamples and quantises a clip.
pub fn compress_clip(
    clip: &AnimationIr,
    settings: &AnimSettings,
) -> Result<CompressedClip, AssetError> {
    if !(settings.sample_rate > 0.0 && settings.sample_rate <= MAX_CLIP_SAMPLE_RATE) {
        return Err(AssetError::Anim("sample rate must be in (0, 1000]".into()));
    }
    if !clip.duration.is_finite() || clip.duration < 0.0 || clip.duration > MAX_CLIP_SECONDS {
        return Err(AssetError::Anim(format!(
            "{}: duration {} is not between 0 and an hour",
            clip.name, clip.duration
        )));
    }
    let frame_count = clip_frame_count(clip.duration, settings.sample_rate);
    let expanded: u64 = clip
        .channels
        .iter()
        .filter(|c| c.components > 0 && !c.times.is_empty())
        .map(|c| track_ir_values(frame_count, c.components as usize))
        .sum();
    if expanded > MAX_CLIP_IR_VALUES {
        return Err(AssetError::Anim(format!(
            "{}: {expanded} sampled values is over the clip budget of {MAX_CLIP_IR_VALUES}; \
             lower the sample rate or split the clip",
            clip.name
        )));
    }
    let time = |frame: u32| (frame as f32 / settings.sample_rate).min(clip.duration);
    let mut tracks = Vec::new();
    for channel in &clip.channels {
        let components = channel.components as usize;
        if components == 0 || channel.times.is_empty() {
            continue;
        }
        // Rows of sampled values, one per frame.
        let mut rows: Vec<Vec<f32>> = (0..frame_count).map(|f| channel.sample(time(f))).collect();
        if rows.iter().any(|r| r.len() != components) {
            return Err(AssetError::Anim(format!(
                "{}: bad channel values",
                clip.name
            )));
        }
        if channel.path == AnimPath::Rotation {
            // Keep each quaternion in the hemisphere of the one before it.
            for f in 1..rows.len() {
                let dot: f32 = (0..4).map(|c| rows[f][c] * rows[f - 1][c]).sum();
                if dot < 0.0 {
                    for v in &mut rows[f] {
                        *v = -*v;
                    }
                }
            }
        }
        let tolerance = settings.tolerance(channel.path);
        let channels = (0..components)
            .map(|c| quantise(&rows.iter().map(|r| r[c]).collect::<Vec<_>>(), tolerance))
            .collect();
        tracks.push(Track {
            node: channel.node,
            path: channel.path,
            channels,
        });
    }
    Ok(CompressedClip {
        name: clip.name.clone(),
        duration: clip.duration,
        sample_rate: settings.sample_rate,
        frame_count,
        tracks,
    })
}

fn quantise(values: &[f32], tolerance: f32) -> QuantChannel {
    let min = values.iter().copied().fold(f32::INFINITY, f32::min);
    let max = values.iter().copied().fold(f32::NEG_INFINITY, f32::max);
    let extent = max - min;
    if extent <= tolerance {
        // Every value is within the tolerance of the midpoint.
        return QuantChannel {
            min: min + extent * 0.5,
            step: 0.0,
            bits: 0,
            data: Vec::new(),
        };
    }
    // The fewest bits whose levels cover the range at twice the tolerance: `ceil(log2(x))`,
    // counted with exact powers of two rather than the platform's `log2`, so every host starts
    // the search at the same width (APIPE-48).
    let need = extent / (2.0 * tolerance) + 1.0;
    let start = (1u8..=24)
        .find(|bits| (1u32 << bits) as f32 >= need)
        .unwrap_or(24);
    for bits in start..=24 {
        let levels = ((1u32 << bits) - 1) as f32;
        let step = extent / levels;
        let codes: Vec<u32> = values
            .iter()
            .map(|v| (((v - min) / step).round().clamp(0.0, levels)) as u32)
            .collect();
        let ok = values
            .iter()
            .zip(&codes)
            .all(|(v, q)| (min + *q as f32 * step - v).abs() <= tolerance);
        if ok {
            let mut data = vec![0u8; (values.len() * bits as usize).div_ceil(8)];
            for (i, q) in codes.iter().enumerate() {
                write_bits(&mut data, i * bits as usize, bits, *q);
            }
            return QuantChannel {
                min,
                step,
                bits,
                data,
            };
        }
    }
    QuantChannel {
        min: 0.0,
        step: 0.0,
        bits: RAW_BITS,
        data: values.iter().flat_map(|v| v.to_le_bytes()).collect(),
    }
}

fn write_bits(data: &mut [u8], at: usize, bits: u8, value: u32) {
    for b in 0..bits as usize {
        if value >> b & 1 == 1 {
            let bit = at + b;
            data[bit / 8] |= 1 << (bit % 8);
        }
    }
}

fn read_bits(data: &[u8], at: usize, bits: u8) -> u32 {
    let mut out = 0;
    for b in 0..bits as usize {
        let bit = at + b;
        if data[bit / 8] >> (bit % 8) & 1 == 1 {
            out |= 1 << b;
        }
    }
    out
}

impl CompressedClip {
    /// The values of track `track` at frame `frame` (clamped). Rotations are renormalised.
    pub fn frame(&self, track: usize, frame: u32) -> Vec<f32> {
        let frame = frame.min(self.frame_count.saturating_sub(1)) as usize;
        let t = &self.tracks[track];
        let mut out: Vec<f32> = t.channels.iter().map(|c| c.value(frame)).collect();
        if t.path == AnimPath::Rotation {
            let len = out.iter().map(|v| v * v).sum::<f32>().sqrt();
            if len > 0.0 {
                for v in &mut out {
                    *v /= len;
                }
            }
        }
        out
    }

    /// The values of a track at `time` seconds, interpolated between frames (normalised lerp
    /// for rotations).
    pub fn sample(&self, track: usize, time: f32) -> Vec<f32> {
        let at = (time.max(0.0) * self.sample_rate).min((self.frame_count - 1) as f32);
        let f0 = at.floor() as u32;
        let s = at - f0 as f32;
        let (a, b) = (self.frame(track, f0), self.frame(track, f0 + 1));
        let mut out: Vec<f32> = a.iter().zip(&b).map(|(x, y)| x + (y - x) * s).collect();
        if self.tracks[track].path == AnimPath::Rotation {
            let len = out.iter().map(|v| v * v).sum::<f32>().sqrt();
            if len > 0.0 {
                for v in &mut out {
                    *v /= len;
                }
            }
        }
        out
    }

    /// The clip as linear keys, one per frame at the cook's sample rate, with the values
    /// [`CompressedClip::frame`] gives (rotations renormalised). A clip loaded from a package
    /// reaches the same IR a source import gives, so the same code plays both.
    pub fn to_ir(&self) -> AnimationIr {
        let times: Vec<f32> = (0..self.frame_count)
            .map(|f| (f as f32 / self.sample_rate).min(self.duration))
            .collect();
        let channels = self
            .tracks
            .iter()
            .enumerate()
            .map(|(index, track)| AnimChannelIr {
                node: track.node,
                path: track.path,
                interpolation: Interpolation::Linear,
                times: times.clone(),
                values: (0..self.frame_count)
                    .flat_map(|f| self.frame(index, f))
                    .collect(),
                components: track.channels.len() as u32,
            })
            .collect();
        AnimationIr {
            name: self.name.clone(),
            duration: self.duration,
            channels,
        }
    }

    /// Bytes of quantised data, for reports.
    pub fn data_bytes(&self) -> usize {
        self.tracks
            .iter()
            .flat_map(|t| &t.channels)
            .map(|c| c.data.len() + 9)
            .sum()
    }

    pub fn encode(&self) -> Vec<u8> {
        let mut w = Writer::with_magic(MANI_MAGIC, MANI_VERSION);
        w.str(&self.name);
        w.f32(self.duration);
        w.f32(self.sample_rate);
        w.u32(self.frame_count);
        w.len(self.tracks.len());
        for t in &self.tracks {
            w.u32(t.node);
            w.put(&t.path);
            w.len(t.channels.len());
            for c in &t.channels {
                w.f32(c.min);
                w.f32(c.step);
                w.u8(c.bits);
                w.blob(&c.data);
            }
        }
        w.finish()
    }

    pub fn decode(bytes: &[u8]) -> Result<Self, AssetError> {
        let (mut r, _) = Reader::with_magic(bytes, MANI_MAGIC, MANI_VERSION, "cooked clip")?;
        let name = r.str()?;
        let duration = r.f32()?;
        let sample_rate = r.f32()?;
        let frame_count = r.u32()?;
        // The header must be one the cook writes: a rate and duration in range, and the frame
        // count those give, so a few bytes cannot declare billions of frames (APIPE-29).
        if !(sample_rate > 0.0 && sample_rate <= MAX_CLIP_SAMPLE_RATE)
            || !(0.0..=MAX_CLIP_SECONDS).contains(&duration)
            || frame_count != clip_frame_count(duration, sample_rate)
        {
            return Err(r.err("bad clip header").into());
        }
        let track_count = r.len(9)?;
        let mut tracks = Vec::with_capacity(track_count);
        let mut expanded = 0u64;
        for _ in 0..track_count {
            let node = r.u32()?;
            let path: AnimPath = r.get()?;
            let n = r.len(13)?;
            expanded += track_ir_values(frame_count, n);
            if expanded > MAX_CLIP_IR_VALUES {
                return Err(r.err("the clip expands past its budget").into());
            }
            let mut channels = Vec::with_capacity(n);
            for _ in 0..n {
                let min = r.f32()?;
                let step = r.f32()?;
                let bits = r.u8()?;
                let data = r.blob()?;
                let need = match bits {
                    0 => 0,
                    RAW_BITS => frame_count as usize * 4,
                    1..=24 => (frame_count as usize * bits as usize).div_ceil(8),
                    _ => return Err(r.err("bad bit width").into()),
                };
                if data.len() != need {
                    return Err(r.err("channel data does not match its frames").into());
                }
                channels.push(QuantChannel {
                    min,
                    step,
                    bits,
                    data,
                });
            }
            tracks.push(Track {
                node,
                path,
                channels,
            });
        }
        r.end()?;
        Ok(Self {
            name,
            duration,
            sample_rate,
            frame_count,
            tracks,
        })
    }
}

impl Wire for CompressedClip {
    fn put(&self, w: &mut Writer) {
        w.blob(&self.encode());
    }
    fn get(r: &mut Reader<'_>) -> Result<Self, euc_asset_format::FormatError> {
        // `decode` reports only format errors, so the variant and text carry over.
        Self::decode(&r.blob()?).map_err(|e| match e {
            AssetError::Format(why) => euc_asset_format::FormatError::Format(why),
            other => euc_asset_format::FormatError::Format(other.to_string()),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ir::{AnimChannelIr, Interpolation};

    fn clip() -> AnimationIr {
        let times: Vec<f32> = (0..=40).map(|i| i as f32 * 0.05).collect();
        let translation: Vec<f32> = times
            .iter()
            .flat_map(|t| [t.sin() * 2.0, 1.5, (t * 3.0).cos() * 0.25])
            .collect();
        let rotation: Vec<f32> = times
            .iter()
            .flat_map(|t| {
                let half = t * 1.7;
                // Flip sign every other key to check hemisphere handling.
                let s = if (t * 20.0) as i32 % 2 == 0 {
                    1.0
                } else {
                    -1.0
                };
                [0.0, half.sin() * s, 0.0, half.cos() * s]
            })
            .collect();
        AnimationIr {
            name: "walk".into(),
            duration: 2.0,
            channels: vec![
                AnimChannelIr {
                    node: 3,
                    path: AnimPath::Translation,
                    interpolation: Interpolation::Linear,
                    times: times.clone(),
                    values: translation,
                    components: 3,
                },
                AnimChannelIr {
                    node: 4,
                    path: AnimPath::Rotation,
                    interpolation: Interpolation::Linear,
                    times: times.clone(),
                    values: rotation,
                    components: 4,
                },
                AnimChannelIr {
                    node: 4,
                    path: AnimPath::Scale,
                    interpolation: Interpolation::Step,
                    times: vec![0.0],
                    values: vec![1.0, 1.0, 1.0],
                    components: 3,
                },
            ],
        }
    }

    #[test]
    fn compression_meets_its_error_bound() {
        let clip = clip();
        let settings = AnimSettings::default();
        let packed = compress_clip(&clip, &settings).unwrap();
        assert_eq!(packed.frame_count, 61);
        for (index, track) in packed.tracks.iter().enumerate() {
            let source = &clip.channels[index];
            let tolerance = settings.tolerance(track.path);
            for f in 0..packed.frame_count {
                let t = (f as f32 / settings.sample_rate).min(clip.duration);
                let mut want = source.sample(t);
                let got = packed.frame(index, f);
                if track.path == AnimPath::Rotation {
                    let dot: f32 = want.iter().zip(&got).map(|(a, b)| a * b).sum();
                    if dot < 0.0 {
                        want.iter_mut().for_each(|v| *v = -*v);
                    }
                    let dot = dot.abs().min(1.0);
                    let angle = 2.0 * dot.acos();
                    assert!(angle <= 4.0 * tolerance + 1e-3, "frame {f}: {angle} rad");
                } else {
                    for (a, b) in want.iter().zip(&got) {
                        assert!((a - b).abs() <= tolerance * 1.0001, "frame {f}: {a} vs {b}");
                    }
                }
            }
        }
        // The constant scale takes no bits.
        assert!(packed.tracks[2].channels.iter().all(|c| c.bits == 0));
        let raw = clip
            .channels
            .iter()
            .map(|c| c.values.len() * 4)
            .sum::<usize>();
        assert!(
            packed.data_bytes() < raw,
            "{} vs {raw}",
            packed.data_bytes()
        );
    }

    #[test]
    fn decoding_is_bit_stable_and_hostile_clips_error() {
        let settings = AnimSettings::default();
        let a = compress_clip(&clip(), &settings).unwrap();
        let b = compress_clip(&clip(), &settings).unwrap();
        let bytes = a.encode();
        assert_eq!(bytes, b.encode(), "compression is deterministic");
        let back = CompressedClip::decode(&bytes).unwrap();
        assert_eq!(back, a);
        for track in 0..a.tracks.len() {
            for f in 0..a.frame_count {
                let x: Vec<u32> = a.frame(track, f).iter().map(|v| v.to_bits()).collect();
                let y: Vec<u32> = back.frame(track, f).iter().map(|v| v.to_bits()).collect();
                assert_eq!(x, y);
            }
        }
        let mid = a.sample(1, 0.51);
        assert!((mid.iter().map(|v| v * v).sum::<f32>() - 1.0).abs() < 1e-5);
        for cut in [0, 6, bytes.len() / 2, bytes.len() - 1] {
            assert!(CompressedClip::decode(&bytes[..cut]).is_err());
        }
        let mut long = clip();
        long.duration = f32::INFINITY;
        assert!(compress_clip(&long, &settings).is_err());
    }

    /// A header in the old format's shape: magic, name, duration, rate, frame count, then
    /// tracks of 0-bit channels, which carry no data whatever the frame count.
    fn crafted(duration: f32, rate: f32, frames: u32, tracks: usize, channels: usize) -> Vec<u8> {
        let mut w = Writer::with_magic(MANI_MAGIC, MANI_VERSION);
        w.str("crafted");
        w.f32(duration);
        w.f32(rate);
        w.u32(frames);
        w.len(tracks);
        for _ in 0..tracks {
            w.u32(0);
            w.put(&AnimPath::Translation);
            w.len(channels);
            for _ in 0..channels {
                w.f32(0.0);
                w.f32(0.0);
                w.u8(0);
                w.blob(&[]);
            }
        }
        w.finish()
    }

    #[test]
    fn a_crafted_clip_with_a_huge_frame_count_is_refused_before_it_allocates() {
        // About 60 bytes that once asked `to_ir` for u32::MAX keys.
        let huge = crafted(1.0, 30.0, u32::MAX, 1, 3);
        assert!(huge.len() < 100, "{}", huge.len());
        let err = CompressedClip::decode(&huge).unwrap_err();
        assert!(err.to_string().contains("bad clip header"), "{err}");
        // A frame count that matches an in-range header, but many tracks of 0-bit channels
        // that expand past the budget, is refused too.
        let frames = clip_frame_count(MAX_CLIP_SECONDS, MAX_CLIP_SAMPLE_RATE);
        let wide = crafted(MAX_CLIP_SECONDS, MAX_CLIP_SAMPLE_RATE, frames, 64, 4);
        let err = CompressedClip::decode(&wide).unwrap_err();
        assert!(err.to_string().contains("budget"), "{err}");
        // Out-of-range rates and durations are refused.
        for (d, r) in [
            (1.0, 0.0),
            (1.0, 2000.0),
            (-1.0, 30.0),
            (7200.0, 30.0),
            (f32::NAN, 30.0),
        ] {
            assert!(
                CompressedClip::decode(&crafted(d, r, 31, 1, 3)).is_err(),
                "{d} {r}"
            );
        }
        // A small clip of the same shape still decodes and expands as before.
        let ok = CompressedClip::decode(&crafted(1.0, 30.0, 31, 2, 3)).unwrap();
        assert_eq!(ok.to_ir().channels[0].times.len(), 31);
    }

    #[test]
    fn the_cook_refuses_a_clip_over_the_expansion_budget() {
        let mut long = clip();
        long.duration = MAX_CLIP_SECONDS;
        let settings = AnimSettings {
            sample_rate: MAX_CLIP_SAMPLE_RATE,
            ..AnimSettings::default()
        };
        let channels = long.channels.clone();
        while long.channels.len() < 32 {
            long.channels.extend(channels.iter().cloned());
        }
        let err = compress_clip(&long, &settings).unwrap_err();
        assert!(err.to_string().contains("budget"), "{err}");
    }

    /// The `acos` slerp the resampler used before APIPE-48, verbatim.
    #[allow(
        clippy::disallowed_methods,
        reason = "the old platform copy, for comparison"
    )]
    fn acos_slerp(a: [f32; 4], b: [f32; 4], t: f32) -> [f32; 4] {
        let mut dot = a[0] * b[0] + a[1] * b[1] + a[2] * b[2] + a[3] * b[3];
        let b = if dot < 0.0 {
            dot = -dot;
            [-b[0], -b[1], -b[2], -b[3]]
        } else {
            b
        };
        if dot > 0.9995 {
            return crate::ir::normalize4(std::array::from_fn(|i| a[i] + (b[i] - a[i]) * t));
        }
        let theta = dot.clamp(-1.0, 1.0).acos();
        let sin = theta.sin();
        let wa = ((1.0 - t) * theta).sin() / sin;
        let wb = (t * theta).sin() / sin;
        crate::ir::normalize4(std::array::from_fn(|i| a[i] * wa + b[i] * wb))
    }

    /// A clip whose rotation keys are literals, so its source is the same on every host, and
    /// far enough apart that resampling takes the sine path between 30 fps frames.
    fn literal_rotation_clip() -> AnimationIr {
        let keys: [[f32; 4]; 4] = [
            [0.0, 0.0, 0.0, 1.0],
            [0.2, 0.55, -0.1, 0.8],
            [-0.45, 0.3, 0.6, -0.59],
            [0.7, -0.1, 0.05, 0.7],
        ];
        AnimationIr {
            name: "turn".into(),
            duration: 1.3,
            channels: vec![AnimChannelIr {
                node: 1,
                path: AnimPath::Rotation,
                interpolation: Interpolation::Linear,
                times: vec![0.0, 0.37, 0.81, 1.3],
                values: keys.iter().flatten().copied().collect(),
                components: 4,
            }],
        }
    }

    /// A clip resampled where the old `acos` slerp and the strict `atan2` one round apart cooks
    /// to pinned bytes: the resampler uses only the soft maths, so every host writes these
    /// (APIPE-48).
    #[test]
    fn resampled_rotations_cook_to_pinned_bytes() {
        let clip = literal_rotation_clip();
        let channel = &clip.channels[0];
        let settings = AnimSettings::default();
        let mut apart = 0;
        for f in 0..=39 {
            let t = (f as f32 / settings.sample_rate).min(clip.duration);
            let next = channel.times.partition_point(|k| *k <= t).clamp(1, 3);
            let (t0, t1) = (channel.times[next - 1], channel.times[next]);
            let s = ((t - t0) / (t1 - t0)).clamp(0.0, 1.0);
            let key = |k: usize| -> [f32; 4] { std::array::from_fn(|i| channel.values[k * 4 + i]) };
            let new = crate::ir::slerp(key(next - 1), key(next), s);
            let old = acos_slerp(key(next - 1), key(next), s);
            apart += usize::from(new.map(f32::to_bits) != old.map(f32::to_bits));
        }
        assert!(apart > 0, "no frame where the two slerps round apart");
        let bytes = compress_clip(&clip, &settings).unwrap().encode();
        let hash = euc_asset_db::ContentHash::of(&bytes).to_hex();
        assert_eq!(
            hash,
            "49f53cd8a102c76bc9e01e81ce8f07a5e326b33ca5bcd27648a89790dc193d2f"
        );
    }
}
