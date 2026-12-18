//! The animation texture (CHAR-07): a crowd skeleton's clips baked into one atlas of bone
//! palettes, one row a frame, which `vs_crowd` samples to skin a crowd body with no compute pass.
//!
//! A row holds, per joint, the 12 floats of the joint's palette entry (three rows of four,
//! row-major, in skeleton space, already multiplied by the inverse bind), as
//! [`crate::CharacterPose`] holds them. Row 0 is the bind row (every joint the identity); clips
//! follow in the order added, each a contiguous run of rows. On the GPU the atlas is an
//! `Rgba32Float` texture `joints × 3` texels wide and `rows` high: texel `(3j + r, row)` is row `r`
//! of joint `j`'s matrix.
//!
//! [`AnimTexture::sample_rows`] is the CPU twin of the shader's fetch: the same wrap, the same
//! frame pick and the same `mix` per float. The bake itself is `euc_client::bake_crowd_atlas`,
//! since this crate does not link `euc_animation` (CHAR-D5).
//!
//! # `.manimtex` version 1 (little-endian, one valid encoding)
//!
//! ```text
//! header 24 B  magic "MATX", version u16 (1), format u16 (0: Rgba32Float, three texels a joint),
//!              joints u16, clips u16, rows u32 (the bind row included), bake_hz f32, 4 zero bytes
//! clips  24 B  key u64, first_row u32, frames u16, 2 zero bytes, duration_s f32, 4 zero bytes
//! rows         rows × joints × 12 f32
//! ```
//!
//! Nothing may follow the rows. [`AnimTexture::from_bytes`] refuses anything else and never
//! panics.

/// The first four bytes of a `.manimtex`.
pub const ANIMTEX_MAGIC: [u8; 4] = *b"MATX";
/// The `.manimtex` version this build reads and writes.
pub const ANIMTEX_VERSION: u16 = 1;
/// Largest side of the atlas texture, in texels: WebGPU's default 2D texture limit.
pub const MAX_ANIMTEX_DIM: u32 = 8192;
/// The rate the spec bakes crowd clips at, in frames a second. A constant of the data.
pub const CROWD_BAKE_HZ: f32 = 30.0;

const HEADER_LEN: usize = 24;
const CLIP_LEN: usize = 24;
const FORMAT_RGBA32F: u16 = 0;
const IDENTITY: [f32; 12] = [1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0];

/// A clip's index in an atlas's clip table.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct CrowdClip(pub u16);

/// One clip of an atlas: animation's clip key (`crowd_clip_key`), where its rows start, how
/// many frames it has, and its length.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AnimTextureClip {
    pub key: u64,
    pub first_row: u32,
    pub frames: u16,
    pub duration_s: f32,
}

/// Why an animation texture cannot be made or read.
#[derive(Debug, thiserror::Error, PartialEq)]
pub enum AnimTextureError {
    #[error("malformed animation texture: {0}")]
    Malformed(String),
    #[error("animation texture past the limits: {0}")]
    TooLarge(String),
    #[error("clip key {0:#x} is in the atlas twice")]
    DuplicateClip(u64),
    #[error("bad clip: {0}")]
    BadClip(String),
}

/// A bone-palette atlas: the bind row, then each clip's frames.
#[derive(Clone, Debug, PartialEq)]
pub struct AnimTexture {
    joints: u16,
    bake_hz: f32,
    clips: Vec<AnimTextureClip>,
    /// `rows × joints` palette entries, row-major.
    data: Vec<[f32; 12]>,
}

fn finite(v: &[f32; 12]) -> bool {
    v.iter().all(|x| x.is_finite())
}

fn width_ok(joints: u16) -> bool {
    joints >= 1 && u32::from(joints) * 3 <= MAX_ANIMTEX_DIM
}

impl AnimTexture {
    /// An atlas for a skeleton of `joints` joints baked at `bake_hz`, holding the bind row.
    pub fn new(joints: u16, bake_hz: f32) -> Result<Self, AnimTextureError> {
        if !width_ok(joints) {
            return Err(AnimTextureError::TooLarge(format!(
                "{joints} joints; 1 to {} fit in a {MAX_ANIMTEX_DIM}-texel row",
                MAX_ANIMTEX_DIM / 3
            )));
        }
        if !(bake_hz.is_finite() && (1.0..=120.0).contains(&bake_hz)) {
            return Err(AnimTextureError::BadClip(format!(
                "a bake rate of {bake_hz} Hz is not 1 to 120"
            )));
        }
        Ok(Self {
            joints,
            bake_hz,
            clips: Vec::new(),
            data: vec![IDENTITY; usize::from(joints)],
        })
    }

    /// Adds a clip: `rows` holds `frames × joints` palette entries, frame-major. Refused for a
    /// duplicate key, no frames, rows of the wrong count or not finite, a length that is not
    /// finite and positive, or an atlas past [`MAX_ANIMTEX_DIM`] rows.
    pub fn add_clip(
        &mut self,
        key: u64,
        duration_s: f32,
        frames: u16,
        rows: &[[f32; 12]],
    ) -> Result<CrowdClip, AnimTextureError> {
        if self.clips.iter().any(|c| c.key == key) {
            return Err(AnimTextureError::DuplicateClip(key));
        }
        if self.clips.len() >= usize::from(u16::MAX) {
            return Err(AnimTextureError::TooLarge("65,535 clips".to_string()));
        }
        if frames == 0 {
            return Err(AnimTextureError::BadClip(format!(
                "clip {key:#x} has no frames"
            )));
        }
        if !(duration_s.is_finite() && duration_s > 0.0) {
            return Err(AnimTextureError::BadClip(format!(
                "clip {key:#x} lasts {duration_s} s"
            )));
        }
        let want = usize::from(frames) * usize::from(self.joints);
        if rows.len() != want {
            return Err(AnimTextureError::BadClip(format!(
                "clip {key:#x} has {} palette entries, not {frames} frames × {} joints",
                rows.len(),
                self.joints
            )));
        }
        if !rows.iter().all(finite) {
            return Err(AnimTextureError::BadClip(format!(
                "clip {key:#x} has a value that is not finite"
            )));
        }
        let first_row = self.rows();
        if u64::from(first_row) + u64::from(frames) > u64::from(MAX_ANIMTEX_DIM) {
            return Err(AnimTextureError::TooLarge(format!(
                "{} rows; at most {MAX_ANIMTEX_DIM}",
                u64::from(first_row) + u64::from(frames)
            )));
        }
        self.clips.push(AnimTextureClip {
            key,
            first_row,
            frames,
            duration_s,
        });
        self.data.extend_from_slice(rows);
        Ok(CrowdClip((self.clips.len() - 1) as u16))
    }

    /// The clip with animation's key `key`.
    pub fn clip(&self, key: u64) -> Option<CrowdClip> {
        self.clips
            .iter()
            .position(|c| c.key == key)
            .map(|i| CrowdClip(i as u16))
    }

    pub fn clips(&self) -> &[AnimTextureClip] {
        &self.clips
    }

    /// The clip's entry; `None` for an index past the table.
    pub fn clip_info(&self, clip: CrowdClip) -> Option<AnimTextureClip> {
        self.clips.get(usize::from(clip.0)).copied()
    }

    pub fn joints(&self) -> u16 {
        self.joints
    }

    /// Rows, the bind row included.
    pub fn rows(&self) -> u32 {
        (self.data.len() / usize::from(self.joints)) as u32
    }

    pub fn bake_hz(&self) -> f32 {
        self.bake_hz
    }

    /// Bytes of the texture on the GPU.
    pub fn resident_bytes(&self) -> u64 {
        self.data.len() as u64 * 48
    }

    /// The texture's width and height in texels.
    pub fn extent(&self) -> (u32, u32) {
        (u32::from(self.joints) * 3, self.rows())
    }

    /// The texels, row by row, four floats each: what the GPU texture holds.
    pub fn texels(&self) -> Vec<f32> {
        let mut out = Vec::with_capacity(self.data.len() * 12);
        for entry in &self.data {
            out.extend_from_slice(entry);
        }
        out
    }

    /// The palette entries of one row.
    pub fn row(&self, row: u32) -> Option<&[[f32; 12]]> {
        let j = usize::from(self.joints);
        let start = row as usize * j;
        self.data.get(start..start + j)
    }

    /// The first row and frame count `vs_crowd` reads for `clip`: the bind row, one frame, for
    /// `None` or a clip past the table.
    pub fn clip_rows(&self, clip: Option<CrowdClip>) -> (u32, u32) {
        match clip.and_then(|c| self.clip_info(c)) {
            Some(info) => (info.first_row, u32::from(info.frames)),
            None => (0, 1),
        }
    }

    /// The CPU twin of `vs_crowd`'s palette fetch: the palette of `clip` at `phase`, one entry a
    /// joint, into `out`. The phase wraps (NaN or infinite is 0); frame `a = floor(phase ×
    /// frames)` is mixed toward the next, which wraps to the first. `None` is the bind row.
    pub fn sample_rows(&self, clip: Option<CrowdClip>, phase: f32, out: &mut Vec<[f32; 12]>) {
        out.clear();
        let (first, frames) = self.clip_rows(clip);
        let (a, b, t) = frame_pick(phase, frames);
        let j = usize::from(self.joints);
        for joint in 0..j {
            let ra = &self.data[(first + a) as usize * j + joint];
            let rb = &self.data[(first + b) as usize * j + joint];
            let mut m = [0.0f32; 12];
            for k in 0..12 {
                m[k] = mix(ra[k], rb[k], t);
            }
            out.push(m);
        }
    }

    /// The palette a fading crowd body draws (ANIM-27): `mix(from, to, 1 − weight)` per float
    /// of [`Self::sample_rows`]`(from_clip, from_phase)` and `sample_rows(clip, phase)`, into
    /// `out`, in `vs_crowd`'s order. `scratch` holds the outgoing clip's rows. `weight` is
    /// clamped to 0..=1 (NaN is 0), so weight 1 is the outgoing clip's palette exactly.
    #[allow(clippy::too_many_arguments)]
    pub fn sample_clip_fade(
        &self,
        clip: Option<CrowdClip>,
        phase: f32,
        from_clip: Option<CrowdClip>,
        from_phase: f32,
        weight: f32,
        scratch: &mut Vec<[f32; 12]>,
        out: &mut Vec<[f32; 12]>,
    ) {
        let weight = if weight.is_nan() {
            0.0
        } else {
            weight.clamp(0.0, 1.0)
        };
        self.sample_rows(from_clip, from_phase, scratch);
        self.sample_rows(clip, phase, out);
        let t = 1.0 - weight;
        for (to, from) in out.iter_mut().zip(scratch.iter()) {
            for k in 0..12 {
                to[k] = mix(from[k], to[k], t);
            }
        }
    }

    /// The `.manimtex` v1 bytes.
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut out =
            Vec::with_capacity(HEADER_LEN + self.clips.len() * CLIP_LEN + self.data.len() * 48);
        out.extend_from_slice(&ANIMTEX_MAGIC);
        out.extend_from_slice(&ANIMTEX_VERSION.to_le_bytes());
        out.extend_from_slice(&FORMAT_RGBA32F.to_le_bytes());
        out.extend_from_slice(&self.joints.to_le_bytes());
        out.extend_from_slice(&(self.clips.len() as u16).to_le_bytes());
        out.extend_from_slice(&self.rows().to_le_bytes());
        out.extend_from_slice(&self.bake_hz.to_le_bytes());
        out.extend_from_slice(&[0; 4]);
        for clip in &self.clips {
            out.extend_from_slice(&clip.key.to_le_bytes());
            out.extend_from_slice(&clip.first_row.to_le_bytes());
            out.extend_from_slice(&clip.frames.to_le_bytes());
            out.extend_from_slice(&[0; 2]);
            out.extend_from_slice(&clip.duration_s.to_le_bytes());
            out.extend_from_slice(&[0; 4]);
        }
        for entry in &self.data {
            for v in entry {
                out.extend_from_slice(&v.to_le_bytes());
            }
        }
        out
    }

    /// Reads `.manimtex` v1 bytes. Every fault is refused with what is wrong; no input panics.
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, AnimTextureError> {
        let bad = |why: String| Err(AnimTextureError::Malformed(why));
        if bytes.len() < HEADER_LEN {
            return bad(format!("{} bytes is shorter than the header", bytes.len()));
        }
        let u16_at = |at: usize| u16::from_le_bytes([bytes[at], bytes[at + 1]]);
        let u32_at = |at: usize| {
            u32::from_le_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]])
        };
        let f32_at = |at: usize| f32::from_bits(u32_at(at));
        if bytes[0..4] != ANIMTEX_MAGIC {
            return bad("the magic is not MATX".to_string());
        }
        let version = u16_at(4);
        if version != ANIMTEX_VERSION {
            return bad(format!("version {version}; this build reads 1"));
        }
        if u16_at(6) != FORMAT_RGBA32F {
            return bad(format!("format {} is not known", u16_at(6)));
        }
        let joints = u16_at(8);
        let clips = u16_at(10);
        let rows = u32_at(12);
        let bake_hz = f32_at(16);
        if bytes[20..24] != [0; 4] {
            return bad("header padding is not zero".to_string());
        }
        if !width_ok(joints) {
            return bad(format!("{joints} joints is past the limits"));
        }
        if rows == 0 || rows > MAX_ANIMTEX_DIM {
            return bad(format!("{rows} rows is not 1 to {MAX_ANIMTEX_DIM}"));
        }
        if !(bake_hz.is_finite() && (1.0..=120.0).contains(&bake_hz)) {
            return bad(format!("a bake rate of {bake_hz} Hz"));
        }
        let entries = rows as usize * usize::from(joints);
        let want = HEADER_LEN + usize::from(clips) * CLIP_LEN + entries * 48;
        if bytes.len() != want {
            return bad(format!("{} bytes, and the counts say {want}", bytes.len()));
        }
        let mut table = Vec::with_capacity(usize::from(clips));
        let mut next_row = 1u32;
        for i in 0..usize::from(clips) {
            let at = HEADER_LEN + i * CLIP_LEN;
            let key = u64::from_le_bytes([
                bytes[at],
                bytes[at + 1],
                bytes[at + 2],
                bytes[at + 3],
                bytes[at + 4],
                bytes[at + 5],
                bytes[at + 6],
                bytes[at + 7],
            ]);
            let first_row = u32_at(at + 8);
            let frames = u16_at(at + 12);
            let duration_s = f32_at(at + 16);
            if bytes[at + 14..at + 16] != [0; 2] || bytes[at + 20..at + 24] != [0; 4] {
                return bad(format!("clip {i} padding is not zero"));
            }
            if first_row != next_row || frames == 0 {
                return bad(format!("clip {i} does not follow the one before"));
            }
            if !(duration_s.is_finite() && duration_s > 0.0) {
                return bad(format!("clip {i} lasts {duration_s} s"));
            }
            if table.iter().any(|c: &AnimTextureClip| c.key == key) {
                return bad(format!("clip key {key:#x} is in the table twice"));
            }
            next_row = first_row + u32::from(frames);
            if next_row > rows {
                return bad(format!("clip {i} runs past the rows"));
            }
            table.push(AnimTextureClip {
                key,
                first_row,
                frames,
                duration_s,
            });
        }
        if next_row != rows {
            return bad("rows that no clip owns".to_string());
        }
        let base = HEADER_LEN + usize::from(clips) * CLIP_LEN;
        let mut data = Vec::with_capacity(entries);
        for e in 0..entries {
            let mut m = [0.0f32; 12];
            for (k, v) in m.iter_mut().enumerate() {
                *v = f32_at(base + (e * 12 + k) * 4);
            }
            if !finite(&m) {
                return bad(format!("palette entry {e} is not finite"));
            }
            data.push(m);
        }
        if data[..usize::from(joints)]
            .iter()
            .any(|m| m.map(f32::to_bits) != IDENTITY.map(f32::to_bits))
        {
            return bad("the bind row is not the identity".to_string());
        }
        Ok(Self {
            joints,
            bake_hz,
            clips: table,
            data,
        })
    }
}

/// WGSL `mix`: `a + (b − a) × t`, the order of operations the shader uses.
pub(crate) fn mix(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

/// The frames to mix and how far: `(a, b, t)` for `phase` over `frames` frames, as `vs_crowd`
/// picks them.
/// How close, in units of `f32::EPSILON` times the frame number, a scaled phase snaps to a
/// whole frame. `vs_crowd` uses the same.
pub(crate) const SNAP_ULPS: f32 = 4.0;

pub(crate) fn frame_pick(phase: f32, frames: u32) -> (u32, u32, f32) {
    let frames = frames.max(1);
    let p = if phase.is_finite() {
        phase - phase.floor()
    } else {
        0.0
    };
    // `phase - floor(phase)` can round to 1.0 for a tiny negative phase.
    let p = if p >= 1.0 { 0.0 } else { p };
    let f = p * frames as f32;
    // A phase meant as a frame (`f / frames`) can land a rounding step below it; it is that
    // frame, exactly, not a mix of the frame before at a `t` of almost 1.
    let r = f.round();
    let f = if (f - r).abs() <= SNAP_ULPS * f32::EPSILON * r.max(1.0) {
        r % frames as f32
    } else {
        f
    };
    let a = (f.floor() as u32).min(frames - 1);
    let b = (a + 1) % frames;
    let t = f - a as f32;
    (a, b, t)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A palette entry whose every float says which frame and joint it is.
    fn entry(frame: u16, joint: u16) -> [f32; 12] {
        let mut m = IDENTITY;
        m[3] = f32::from(frame);
        m[7] = f32::from(joint);
        m[11] = f32::from(frame) * 0.5 + 1.0;
        m
    }

    fn rows(frames: u16, joints: u16) -> Vec<[f32; 12]> {
        (0..frames)
            .flat_map(|f| (0..joints).map(move |j| entry(f, j)))
            .collect()
    }

    fn sample() -> AnimTexture {
        let mut t = AnimTexture::new(3, CROWD_BAKE_HZ).unwrap();
        t.add_clip(0xA1, 2.0, 4, &rows(4, 3)).unwrap();
        t.add_clip(0xB2, 1.0, 2, &rows(2, 3)).unwrap();
        t
    }

    #[test]
    fn anim_textures_round_trip_and_refuse_bad_bytes() {
        let t = sample();
        let bytes = t.to_bytes();
        let back = AnimTexture::from_bytes(&bytes).unwrap();
        assert_eq!(back, t);
        assert_eq!(back.to_bytes(), bytes);
        for len in 0..bytes.len() {
            assert!(
                AnimTexture::from_bytes(&bytes[..len]).is_err(),
                "length {len}"
            );
        }
        let mut longer = bytes.clone();
        longer.push(0);
        assert!(AnimTexture::from_bytes(&longer).is_err());
        // Seeded single-byte changes: refused, or a texture that writes the changed bytes.
        let mut state = 0x9E37_79B9_7F4A_7C15u64;
        let mut next = || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state
        };
        let (mut refused, mut read) = (0, 0);
        for _ in 0..2_000 {
            let mut b = bytes.clone();
            let at = (next() % b.len() as u64) as usize;
            let value = (next() & 0xFF) as u8;
            if b[at] == value {
                continue;
            }
            b[at] = value;
            match AnimTexture::from_bytes(&b) {
                Ok(t) => {
                    assert_eq!(t.to_bytes(), b);
                    read += 1;
                }
                Err(AnimTextureError::Malformed(why)) => {
                    assert!(!why.is_empty());
                    refused += 1;
                }
                Err(other) => panic!("{other:?}"),
            }
        }
        assert!(refused > 0 && read > 0, "{refused} refused, {read} read");
    }

    #[test]
    fn the_twin_interpolates_and_wraps() {
        let t = sample();
        let clip = t.clip(0xA1);
        assert_eq!(clip, Some(CrowdClip(0)));
        let mut out = Vec::new();
        for f in 0..4u16 {
            t.sample_rows(clip, f32::from(f) / 4.0, &mut out);
            assert_eq!(out.len(), 3);
            for (j, m) in out.iter().enumerate() {
                assert_eq!(*m, entry(f, j as u16), "frame {f}");
            }
        }
        // Halfway between frames 1 and 2.
        t.sample_rows(clip, 0.375, &mut out);
        assert_eq!(out[0][3], 1.5);
        // Near the end, the last frame blends toward frame 0.
        t.sample_rows(clip, 0.999, &mut out);
        assert!(out[0][3] < 3.0 && out[0][3] > 0.0);
        let mut wrapped = Vec::new();
        for (a, b) in [(-0.25f32, 0.75f32), (1.25, 0.25)] {
            t.sample_rows(clip, a, &mut out);
            t.sample_rows(clip, b, &mut wrapped);
            assert_eq!(out, wrapped, "{a} and {b}");
        }
        t.sample_rows(clip, f32::NAN, &mut out);
        t.sample_rows(clip, 0.0, &mut wrapped);
        assert_eq!(out, wrapped);
        t.sample_rows(None, 0.4, &mut out);
        assert!(out.iter().all(|m| *m == IDENTITY));
        assert_eq!(t.clip(0x77), None);
        assert_eq!(t.clip_rows(None), (0, 1));
        assert_eq!(t.clip_rows(t.clip(0xB2)), (5, 2));
        assert_eq!(t.rows(), 7);
        assert_eq!(t.extent(), (9, 7));
        assert_eq!(t.resident_bytes(), 7 * 3 * 48);
    }

    #[test]
    fn atlas_limits_are_refused() {
        assert!(matches!(
            AnimTexture::new(0, 30.0),
            Err(AnimTextureError::TooLarge(_))
        ));
        assert!(matches!(
            AnimTexture::new(2731, 30.0),
            Err(AnimTextureError::TooLarge(_))
        ));
        assert!(AnimTexture::new(2730, 30.0).is_ok());
        for hz in [0.0, 121.0, f32::NAN] {
            assert!(matches!(
                AnimTexture::new(2, hz),
                Err(AnimTextureError::BadClip(_))
            ));
        }
        let mut t = AnimTexture::new(1, 30.0).unwrap();
        let one = |n: u16| vec![IDENTITY; usize::from(n)];
        t.add_clip(1, 1.0, 8191, &one(8191)).unwrap();
        assert!(matches!(
            t.add_clip(2, 1.0, 1, &one(1)),
            Err(AnimTextureError::TooLarge(_))
        ));
        let mut t = AnimTexture::new(2, 30.0).unwrap();
        t.add_clip(5, 1.0, 1, &one(2)).unwrap();
        assert_eq!(
            t.add_clip(5, 1.0, 1, &one(2)),
            Err(AnimTextureError::DuplicateClip(5))
        );
        assert!(matches!(
            t.add_clip(6, 1.0, 2, &one(2)),
            Err(AnimTextureError::BadClip(_))
        ));
        let mut nan = one(2);
        nan[1][4] = f32::NAN;
        assert!(matches!(
            t.add_clip(7, 1.0, 1, &nan),
            Err(AnimTextureError::BadClip(_))
        ));
        assert!(matches!(
            t.add_clip(8, 1.0, 0, &[]),
            Err(AnimTextureError::BadClip(_))
        ));
        for d in [0.0, f32::NAN] {
            assert!(matches!(
                t.add_clip(9, d, 1, &one(2)),
                Err(AnimTextureError::BadClip(_))
            ));
        }
        // None of the refusals changed the atlas.
        assert_eq!(t.clips().len(), 1);
        assert_eq!(t.rows(), 2);
    }

    #[test]
    fn clip_fade_rows_mix_the_two_samples() {
        let t = sample();
        let (a, b) = (t.clip(0xA1), t.clip(0xB2));
        let (mut out, mut scratch) = (Vec::new(), Vec::new());
        let (mut from, mut to) = (Vec::new(), Vec::new());
        for (to_phase, from_phase) in [(0.0f32, 0.3f32), (0.6, 0.875), (0.95, 0.125)] {
            t.sample_rows(a, to_phase, &mut to);
            t.sample_rows(b, from_phase, &mut from);
            for w in [1.0f32, 0.75, 0.5, 0.25] {
                t.sample_clip_fade(a, to_phase, b, from_phase, w, &mut scratch, &mut out);
                assert_eq!(out.len(), 3);
                for (j, m) in out.iter().enumerate() {
                    for k in 0..12 {
                        let want = mix(from[j][k], to[j][k], 1.0 - w);
                        assert_eq!(m[k].to_bits(), want.to_bits(), "w {w}, joint {j}, {k}");
                    }
                }
                if w == 1.0 {
                    assert_eq!(out, from, "weight 1 is the outgoing clip's palette");
                }
            }
        }
        // An unknown clip is the bind row on that side.
        t.sample_clip_fade(a, 0.5, t.clip(0x77), 0.2, 1.0, &mut scratch, &mut out);
        assert!(out.iter().all(|m| *m == IDENTITY));
        t.sample_clip_fade(None, 0.5, b, 0.2, 0.0, &mut scratch, &mut out);
        assert!(out.iter().all(|m| *m == IDENTITY));
    }
}
